//! Phase 2 of the Design graph: sketches, ASM history binding, features and
//! constraints.
//!
//! Phase 2 reads the product prerequisites and the decoded geometry. It does
//! not write the session; the caller merges [`DesignOutputs`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::history::BindingBudget;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{AtomicWorkPool, DecodeContext, WorkBudget};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::Asset;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::subd::SubdSurface;
use cadmpeg_ir::topology::{Body, Face};
use cadmpeg_ir::units::Tolerances;
use std::sync::{atomic::AtomicU64, Arc};

use super::prereqs::{
    append_related_record_headers, collect_related_indices, history_ref_width, ProductPrereqs,
};
use super::{extend_unique_assets, F3dLossCode};
use crate::container::{self, ContainerScan};
use crate::design::decode::dimension_frames as frames;
use crate::design::scope_members::{OperandPlaces, Operands, ScopeGroups};
use crate::history::binding::MAX_HISTORY_BINDING_WORK;
use crate::loss::named_records::NamedRecords;
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_f3d_native::records::{
    bodies::DesignBodyBounds,
    canvas::DesignCanvasImage,
    configuration::DesignConfiguration as NativeDesignConfiguration,
    decal::{DesignDecalImage, DesignRecordHeader},
    dimension_locus_arenas::{DesignDimensionLocusPairs, DesignDimensionNullLocusPairs},
    dimensions::{
        DesignDimensionAnnotationFrame, DesignDimensionLocusGroup, DesignDimensionLocusPair,
        DesignDimensionPresentationFrame, DesignDimensionRecipeRecord,
    },
    entity_header::{DesignEntityHeader, DesignFeatureTimeline},
    feature::{
        scope::DesignParameterScope, surface_ops::DesignSurfaceTrimOperation,
        work_geometry::DesignEdgeTreatmentVertexOperand,
    },
    parameters::DesignParameterCompanion,
    references::{LostEdgeReference, PersistentReference},
    sketch_geometry::{
        SketchCurveIdentity, SketchDerivation, SketchGeometryGroup, SketchPoint, SketchSurface,
        SketchText,
    },
    sketch_links::PersistentSubentityTag,
    sketch_placement::DesignSketchPlacement,
    sketch_relations::SketchRelation,
    topology::{
        body_recipe::DesignBodyRecipeOperand,
        construction::{DesignConstructionOperandGroup, DesignConstructionOperandIdentity},
        edge_identity::{DesignEdgeIdentityOperand, DesignEdgeOperand},
        entity_selection::{DesignEntitySelectionOperand, DesignLoftLegacyBodyCarrier},
        extrude_selection::{DesignExtrudeSelectionGroup, DesignExtrudeSelectionMember},
        face::{DesignFaceOperand, DesignFaceSourceGroup},
        fillet::DesignFilletRadiusGroup,
        historical_context::AsmFaceBoundary,
    },
};
use std::collections::{HashMap, HashSet};

pub(super) struct DesignInputs<'a> {
    pub(super) ctx: &'a DecodeContext<'a>,
    pub(super) scan: &'a ContainerScan<'a>,
    pub(super) prereqs: &'a mut ProductPrereqs,
    pub(super) products: DesignProducts<'a>,
    pub(super) geometry: DesignGeometry<'a>,
}

pub(super) struct DesignProducts<'a> {
    pub(super) occurrences: &'a [Occurrence],
    pub(super) definitions: &'a [cadmpeg_ir::products::ProductDefinition],
}

pub(super) struct DesignGeometry<'a> {
    pub(super) body_keys: &'a [cadmpeg_asm::brep::records::BodyNativeKey],
    pub(super) primary_brep: Option<&'a str>,
    pub(super) bodies: &'a [Body],
    pub(super) faces: &'a [Face],
    pub(super) surfaces: &'a [Surface],
    pub(super) subds: &'a [SubdSurface],
    pub(super) assets: &'a [Asset],
    pub(super) tolerances: &'a Tolerances,
    pub(super) persistent_subentity_tags: &'a [PersistentSubentityTag],
    pub(super) replaced_subentity_tags: &'a [PersistentSubentityTag],
    pub(super) path: DesignPath,
}

#[derive(Clone, Copy)]
pub(super) enum DesignPath {
    Geometry,
    Bodyless,
}

#[derive(Debug, Default)]
pub(super) struct DesignNative {
    pub(super) parameters: Vec<crate::design::parameters::Parameter>,
    pub(super) body_history_tails: crate::history::body_history_tail::BodyHistoryTails,
    pub(super) scope_histories: std::collections::HashMap<String, String>,
    pub(super) inactive_outputs: std::collections::BTreeSet<String>,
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
    sketch_derivations: Vec<SketchDerivation>,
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
        Vec<cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection>,
    design_body_recipe_operands: Vec<DesignBodyRecipeOperand>,
    design_body_reference_tails:
        Vec<cadmpeg_f3d_native::records::body_reference_tail::DesignBodyReferenceTail>,
    design_edge_operands: Vec<DesignEdgeOperand>,
    design_edge_treatment_vertex_operands: Vec<DesignEdgeTreatmentVertexOperand>,
    design_face_operands: Vec<DesignFaceOperand>,
    design_sketch_placements: Vec<DesignSketchPlacement>,
    design_placement_constructions:
        Vec<cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction>,
    pub(super) design_dimension_recipe_records: Vec<DesignDimensionRecipeRecord>,
    pub(super) design_dimension_locus_pairs: DesignDimensionLocusPairs,
    pub(super) design_dimension_annotation_frames: Vec<DesignDimensionAnnotationFrame>,
    design_dimension_presentation_frames: Vec<DesignDimensionPresentationFrame>,
    pub(super) design_dimension_locus_groups: Vec<DesignDimensionLocusGroup>,
    pub(super) design_dimension_null_locus_pairs: DesignDimensionNullLocusPairs,
    design_body_bounds: Vec<DesignBodyBounds>,
    pub(super) design_configurations: Vec<NativeDesignConfiguration>,
    pub(super) configuration_roots_unbound: NamedRecords,
    design_parameter_scopes: Vec<DesignParameterScope>,
    design_record_headers: Vec<DesignRecordHeader>,
    design_surface_trim_operations: Vec<DesignSurfaceTrimOperation>,
    design_sheet_metal_settings:
        Vec<cadmpeg_f3d_native::records::sheet_metal_settings::DesignSheetMetalSettings>,
    sketch_text_extrude_candidates:
        Vec<crate::design::sketch_text_extrude::SketchTextExtrudeCandidate>,
}

impl DesignNative {
    pub(super) fn store(self, native: &mut F3dNative) {
        let Self {
            body_history_tails: _,
            scope_histories: _,
            inactive_outputs: _,
            parameters: _,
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
            sketch_derivations,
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
        native.sketch_derivations = sketch_derivations;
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

#[derive(Debug)]
pub(super) struct DesignOutputs {
    pub(super) tail_nodes: Option<Vec<crate::design::decode::body_reference_tails::TailBodyNodes>>,
    pub(super) native: DesignNative,
    pub(super) assets: Vec<Asset>,
    pub(super) sketches: crate::design::sketches::Sketches,
    pub(super) losses: Vec<LossNote>,
    pub(super) given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
}

pub(super) fn decode_non_history_design_intent(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    prereqs: &ProductPrereqs,
    timelines: &[DesignFeatureTimeline],
    geometry_assets: &[Asset],
) -> Result<DesignOutputs, CodecError> {
    let ProjectedImages {
        assets,
        mut losses,
        decals: design_decal_images,
    } = decode_scope_images(ctx, scan, prereqs, timelines, geometry_assets)?;
    let mut given_up = Vec::new();
    let configurations =
        crate::design::configurations::decode_configurations(ctx, scan, &mut given_up)?;
    let scopes = &prereqs.design_parameter_scopes;
    let parameters = crate::design::parameters::read(
        &crate::design::parameters::Inputs {
            parameters: &prereqs.design_parameters,
            owners: &prereqs.design_parameter_owners,
            companions: &[],
            scopes,
            ordinals: crate::design::features::ordinals(scopes, timelines),
            annotation_frames: &[],
            presentation_frames: &[],
        },
        &mut losses,
    );
    Ok(DesignOutputs {
        tail_nodes: None,
        native: DesignNative {
            parameters,
            design_parameter_scopes: scopes.clone(),
            design_decal_images,
            design_configurations: configurations.documents,
            configuration_roots_unbound: configurations.unbound_roots,
            ..DesignNative::default()
        },
        assets,
        sketches: crate::design::sketches::Sketches::default(),
        losses,
        given_up,
    })
}

struct ScopeImages<'a> {
    ctx: &'a DecodeContext<'a>,
    scan: &'a ContainerScan<'a>,
    scopes: &'a [DesignParameterScope],
    timeline_scopes: &'a std::collections::HashSet<String>,
    canvas: &'a [DesignCanvasImage],
    decal: &'a [DesignDecalImage],
    geometry_assets: &'a [Asset],
}

fn project_scope_images(
    images: &ScopeImages<'_>,
    assets: &mut Vec<Asset>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let scopes = images
        .scopes
        .iter()
        .filter(|scope| images.timeline_scopes.contains(&scope.id))
        .collect::<Vec<_>>();
    let canvas_assets = crate::design::decode::canvas::project_canvas_images(
        images.ctx,
        images.scan,
        &scopes,
        images.canvas,
    )?;
    extend_unique_assets(images.geometry_assets, assets, canvas_assets)?;
    let decal_assets = crate::design::decode::decal::project_decal_images(
        images.ctx,
        images.scan,
        &scopes,
        images.decal,
        losses,
    )?;
    extend_unique_assets(images.geometry_assets, assets, decal_assets)
}

#[derive(Default)]
pub(super) struct ProjectedImages {
    pub(super) assets: Vec<Asset>,
    pub(super) losses: Vec<LossNote>,
    pub(super) decals: Vec<DesignDecalImage>,
}

pub(super) fn decode_scope_images(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    prereqs: &ProductPrereqs,
    timelines: &[DesignFeatureTimeline],
    geometry_assets: &[Asset],
) -> Result<ProjectedImages, CodecError> {
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
    let scopes = &prereqs.design_parameter_scopes;
    let mut assets = Vec::new();
    let mut losses = Vec::new();
    if !scopes.iter().any(|scope| {
        matches!(
            scope.kind(),
            DesignFeatureKind::Canvas | DesignFeatureKind::Decal
        )
    }) {
        return Ok(ProjectedImages::default());
    }
    let decals =
        crate::design::decode::decal::decode_decal_images(scan, scopes, &prereqs.design_types)?;
    project_scope_images(
        &ScopeImages {
            ctx,
            scan,
            scopes,
            timeline_scopes: &crate::design::features::scope_ids(scopes, timelines),
            canvas: &crate::design::decode::canvas::decode_canvas_images(scan, scopes)?,
            decal: &decals,
            geometry_assets,
        },
        &mut assets,
        &mut losses,
    )?;
    Ok(ProjectedImages {
        assets,
        losses,
        decals,
    })
}

pub(super) const HISTORY_PART: &str = "asm-history";

fn decode_asm_history(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    history_brep: &container::BrepFacts,
    budget: &mut BindingBudget<'_>,
    given_up: &mut Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
) -> Result<Option<(AsmHistory, Option<cadmpeg_asm::history::ArchiveKey>)>, CodecError> {
    scan.with_entry_bytes(&history_brep.name, |bytes| {
        let outcome = crate::history::decode_with_budget_from_pool(
            ctx,
            bytes,
            (scan.pool_scope(), &history_brep.name),
            history_ref_width(history_brep),
            history_brep.history_boundary.unwrap_or(0),
            scan.history_pool(),
            budget,
        );
        let raw_key = crate::archive_pool::RawBufferKey::new(scan.pool_scope(), &history_brep.name);
        scan.history_pool().demote_raw_after_bind(&raw_key);
        match outcome {
            Ok(history) => Ok(history),
            Err(failure) => {
                given_up.push(scan.give_up_entry_span_bytes(
                    ctx,
                    (&history_brep.name, bytes),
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
    })
}

#[derive(Default)]
struct Histories {
    decoded: Vec<AsmHistory>,
    given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    /// The BREP streams whose history binding exceeded its work cap.
    unbound: NamedRecords,
    archive_keys: cadmpeg_f3d_native::history_records::fast_map::FastMap<
        String,
        cadmpeg_asm::history::ArchiveKey,
    >,
}

#[derive(Clone, Copy)]
struct HistoryBudget {
    work: usize,
    retained: u64,
}

impl Histories {
    fn read_one(
        &mut self,
        ctx: &DecodeContext<'_>,
        scan: &ContainerScan<'_>,
        brep: &container::BrepFacts,
        budget: &mut BindingBudget<'_>,
        snapshots: &std::collections::HashSet<&str>,
    ) -> Result<(), CodecError> {
        if let Some((mut history, archive_key)) =
            decode_asm_history(ctx, scan, brep, budget, &mut self.given_up)?
        {
            if let Some(key) = archive_key {
                self.archive_keys.insert(history.id.clone(), key);
            }
            if !snapshots
                .iter()
                .any(|blob| crate::history::brep_source::is_history_of_blob(&history.id, blob))
            {
                history.compact_record_archive();
            }
            self.decoded.push(history);
        }
        if budget.work.exhausted() {
            self.unbound.push(&brep.name);
        }
        Ok(())
    }

    fn read(
        &mut self,
        ctx: &DecodeContext<'_>,
        scan: &ContainerScan<'_>,
        breps: &[&container::BrepFacts],
        budget: &mut HistoryBudget,
        snapshots: &std::collections::HashSet<&str>,
        workers: usize,
    ) -> Result<(), CodecError> {
        for brep in breps {
            let work = WorkBudget::new(budget.work);
            self.read_one(
                ctx,
                scan,
                brep,
                &mut BindingBudget {
                    retained: &mut budget.retained,
                    work: &work,
                    pool: None,
                    workers,
                },
                snapshots,
            )?;
            budget.work = work.remaining();
        }
        Ok(())
    }
}

/// The loss of the BREP streams whose history binding exceeded its work cap.
fn unbound_histories_loss(streams: &NamedRecords) -> Option<LossNote> {
    (!streams.is_empty()).then(|| {
        F3dLossCode::HistoryBindingWorkExceeded.note_records(
            streams,
            &format!(
                "ASM history stream(s) keep their bulletin boards and history records without historical topology because binding exceeded the local work cap MAX_HISTORY_BINDING_WORK ({MAX_HISTORY_BINDING_WORK} decoded history records)."
            ),
        )
    })
}

const HEAVY_HISTORY_BYTES: u64 = 8 << 20;
const HEAVY_OPEN_RAW_BYTES_CAP: u64 = 128 << 20;

fn open_heavy_concurrency_cap(workers: usize) -> usize {
    if workers <= 1 {
        return 1;
    }
    let Some(half) = workers.checked_div(2) else {
        return 1;
    };
    half.clamp(2, 4).min(workers)
}

fn decode_histories(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    mut budget: HistoryBudget,
    workers: usize,
    bindings: &[cadmpeg_f3d_native::records::bodies::DesignBodyBinding],
) -> Result<Histories, CodecError> {
    const PARALLEL_WINDOW: u64 = 128 * 1024 * 1024;

    let snapshots = bindings
        .iter()
        .filter(|binding| binding.history_only && binding.pair_count() == 1)
        .map(DesignBodyBinding::blob_name)
        .collect::<std::collections::HashSet<_>>();
    let breps = container::history_breps(scan).collect::<Vec<_>>();
    let mut histories = Histories::default();
    let end = match breps
        .iter()
        .rposition(|brep| brep.uncompressed_len <= PARALLEL_WINDOW)
    {
        Some(last) => last
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("F3D history wave end overflow"))?,
        None => 0,
    };

    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    {
        histories.read(ctx, scan, &breps, &mut budget, &snapshots, 1)?;
        return Ok(histories);
    }

    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    {
        const NORMAL_INFLIGHT: u64 = 64 * 1024 * 1024;
        const WINDOW_LIMIT: usize = 64;
        const HALF_WINDOW_LIMIT: usize = 32;

        enum SlotOutcome {
            Done {
                run: Histories,
                work: usize,
                retained: u64,
                trace: cadmpeg_core::decode::DecodeTrace,
            },
            Fallback,
        }

        struct DispatchState {
            committed: usize,
            aborted: bool,
            in_flight: std::collections::BTreeSet<usize>,
            in_flight_heavy: usize,
            in_flight_heavy_raw: u64,
            in_flight_normal_raw: u64,
            held: std::collections::BTreeMap<usize, SlotOutcome>,
            held_heavy: usize,
            held_heavy_raw: u64,
            held_normal_raw: u64,
            active_outer: usize,
            active_heavy: usize,
        }

        struct AbortOnDrop<'a> {
            state: &'a std::sync::Mutex<DispatchState>,
            cvar: &'a std::sync::Condvar,
            defused: bool,
        }
        impl Drop for AbortOnDrop<'_> {
            fn drop(&mut self) {
                if !self.defused {
                    let mut guard = self
                        .state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.aborted = true;
                    self.cvar.notify_all();
                }
            }
        }

        if workers <= 1 || end <= 1 || ctx.resource_refusal().is_some() {
            histories.read(ctx, scan, &breps, &mut budget, &snapshots, workers)?;
            return Ok(histories);
        }

        let pick_next = |state: &mut DispatchState,
                         heavy_concurrent: usize|
         -> Option<(usize, usize)> {
            if state.aborted || state.committed >= end {
                return None;
            }
            let max_end = state
                .committed
                .checked_add(WINDOW_LIMIT)
                .map_or(end, |next| next.min(end));
            let window_used = state.in_flight.len().checked_add(state.held.len())?;
            if window_used >= WINDOW_LIMIT {
                return None;
            }
            let normal_used = state
                .in_flight_normal_raw
                .checked_add(state.held_normal_raw);
            let mut best_heavy: Option<(usize, u64)> = None;
            let mut heavy_candidates = 0_usize;
            for (idx, brep) in breps.iter().enumerate().take(max_end).skip(state.committed) {
                if state.in_flight.contains(&idx) || state.held.contains_key(&idx) {
                    continue;
                }
                let len = brep.uncompressed_len;
                if len < HEAVY_HISTORY_BYTES {
                    continue;
                }
                heavy_candidates = heavy_candidates.checked_add(1)?;
                let is_head = idx == state.committed;
                let total_heavy = state.in_flight_heavy.checked_add(state.held_heavy);
                let heavy_cap = heavy_concurrent.checked_mul(2);
                let fits = is_head
                    || (state.in_flight_heavy < heavy_concurrent
                        && total_heavy
                            .zip(heavy_cap)
                            .is_some_and(|(total, cap)| total < cap)
                        && (state.in_flight_heavy == 0
                            || state
                                .in_flight_heavy_raw
                                .checked_add(len)
                                .is_some_and(|raw| raw <= HEAVY_OPEN_RAW_BYTES_CAP)));
                if fits && best_heavy.is_none_or(|(_, best_len)| len > best_len) {
                    best_heavy = Some((idx, len));
                }
            }

            let head_unstarted = !state.in_flight.contains(&state.committed)
                && !state.held.contains_key(&state.committed);
            let head_len = breps[state.committed].uncompressed_len;
            let head_heavy = head_len >= HEAVY_HISTORY_BYTES;
            let head_fits = head_heavy
                || state.in_flight.is_empty()
                || normal_used
                    .and_then(|used| used.checked_add(head_len))
                    .is_some_and(|raw| raw <= NORMAL_INFLIGHT);
            let pick = if head_unstarted
                && (head_heavy || state.held.len() >= HALF_WINDOW_LIMIT || best_heavy.is_none())
            {
                if head_fits {
                    Some((state.committed, head_len))
                } else {
                    best_heavy
                }
            } else if let Some(heavy) = best_heavy {
                Some(heavy)
            } else if head_unstarted {
                head_fits.then_some((state.committed, head_len))
            } else {
                let mut best_normal: Option<(usize, u64)> = None;
                for (idx, brep) in breps.iter().enumerate().take(max_end).skip(state.committed) {
                    if state.in_flight.contains(&idx) || state.held.contains_key(&idx) {
                        continue;
                    }
                    let len = brep.uncompressed_len;
                    if len >= HEAVY_HISTORY_BYTES {
                        continue;
                    }
                    let fits = normal_used
                        .and_then(|used| used.checked_add(len))
                        .is_some_and(|raw| raw <= NORMAL_INFLIGHT);
                    if fits && best_normal.is_none_or(|(_, best_len)| len > best_len) {
                        best_normal = Some((idx, len));
                    }
                }
                best_normal
            };

            let (idx, len) = pick?;
            let is_heavy = len >= HEAVY_HISTORY_BYTES;
            let next_active_outer = state.active_outer.checked_add(1)?;
            let item_workers = if is_heavy {
                let next_in_flight_heavy = state.in_flight_heavy.checked_add(1)?;
                let next_in_flight_heavy_raw = state.in_flight_heavy_raw.checked_add(len)?;
                let next_active_heavy = state.active_heavy.checked_add(1)?;
                state.in_flight.insert(idx);
                state.active_outer = next_active_outer;
                state.in_flight_heavy = next_in_flight_heavy;
                state.in_flight_heavy_raw = next_in_flight_heavy_raw;
                state.active_heavy = next_active_heavy;
                let remaining_heavy = heavy_candidates.checked_sub(1)?;
                let effective = if remaining_heavy == 0 {
                    state.active_outer.max(1)
                } else {
                    let pending_heavy = state
                        .active_heavy
                        .checked_add(remaining_heavy)
                        .unwrap_or(heavy_concurrent);
                    state.active_outer.max(heavy_concurrent.min(pending_heavy))
                };
                workers
                    .checked_div(effective)
                    .unwrap_or(1)
                    .clamp(1, workers)
            } else {
                let next_in_flight_normal_raw = state.in_flight_normal_raw.checked_add(len)?;
                state.in_flight.insert(idx);
                state.active_outer = next_active_outer;
                state.in_flight_normal_raw = next_in_flight_normal_raw;
                let remaining_work = max_end
                    .checked_sub(state.committed)
                    .and_then(|span| span.checked_sub(state.in_flight.len()))
                    .and_then(|span| span.checked_sub(state.held.len()))
                    .unwrap_or(0);
                if state.active_outer < workers && remaining_work < workers {
                    workers
                        .checked_div(state.active_outer.max(1))
                        .unwrap_or(1)
                        .clamp(1, 4)
                } else {
                    1
                }
            };
            Some((idx, item_workers))
        };

        let heavy_concurrent = open_heavy_concurrency_cap(workers);
        let outer_threads = workers.min(end);
        let work_pool = Arc::new(AtomicWorkPool::new(budget.work, outer_threads));
        let retained_pool = AtomicU64::new(budget.retained);
        let origin = ctx.checkpoint();
        let dispatch = std::sync::Mutex::new(DispatchState {
            committed: 0,
            aborted: false,
            in_flight: std::collections::BTreeSet::new(),
            in_flight_heavy: 0,
            in_flight_heavy_raw: 0,
            in_flight_normal_raw: 0,
            held: std::collections::BTreeMap::new(),
            held_heavy: 0,
            held_heavy_raw: 0,
            held_normal_raw: 0,
            active_outer: 0,
            active_heavy: 0,
        });
        let cvar = std::sync::Condvar::new();
        let budget_work_limit = budget.work;
        let budget_retained_limit = budget.retained;

        let committed_res = cadmpeg_f3d_native::scoped::scope(|scope| {
            let mut handles = Vec::with_capacity(outer_threads);
            for _ in 0..outer_threads {
                let work_pool = Arc::clone(&work_pool);
                let dispatch = &dispatch;
                let cvar = &cvar;
                let origin = &origin;
                let breps = &breps;
                let snapshots = &snapshots;
                let retained_pool = &retained_pool;
                handles.push(scope.spawn(move || {
                    let mut abort_guard = AbortOnDrop {
                        state: dispatch,
                        cvar,
                        defused: false,
                    };
                    loop {
                        let (idx, item_workers) = {
                            let mut guard = dispatch
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            loop {
                                if guard.aborted || guard.committed >= end {
                                    abort_guard.defused = true;
                                    return;
                                }
                                if let Some(next) = pick_next(&mut guard, heavy_concurrent) {
                                    break next;
                                }
                                guard = cvar
                                    .wait(guard)
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                            }
                        };
                        let brep = breps[idx];
                        let len = brep.uncompressed_len;
                        let is_heavy = len >= HEAVY_HISTORY_BYTES;
                        let arena = cadmpeg_core::decode::DecodeArena::new();
                        let local = origin.resume(&arena);
                        let work = WorkBudget::drawing_from(&work_pool, budget_work_limit);
                        let mut retained = budget_retained_limit;
                        let mut run = Histories::default();
                        let result = run.read_one(
                            &local,
                            scan,
                            brep,
                            &mut BindingBudget {
                                retained: &mut retained,
                                work: &work,
                                pool: Some(retained_pool),
                                workers: item_workers,
                            },
                            snapshots,
                        );
                        let outcome = match (result, budget_retained_limit.checked_sub(retained)) {
                            (Ok(()), Some(retained_used))
                                if run.unbound.is_empty()
                                    && !run
                                        .decoded
                                        .iter()
                                        .any(|history| history.binding_budget_exceeded) =>
                            {
                                SlotOutcome::Done {
                                    run,
                                    work: work.consumed(),
                                    retained: retained_used,
                                    trace: local.take_trace(),
                                }
                            }
                            _ => SlotOutcome::Fallback,
                        };
                        {
                            let mut guard = dispatch
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            guard.in_flight.remove(&idx);
                            if let Some(next) = guard.active_outer.checked_sub(1) {
                                guard.active_outer = next;
                            } else {
                                guard.aborted = true;
                            }
                            if is_heavy {
                                match (
                                    guard.in_flight_heavy.checked_sub(1),
                                    guard.in_flight_heavy_raw.checked_sub(len),
                                    guard.active_heavy.checked_sub(1),
                                ) {
                                    (Some(cnt), Some(raw), Some(active)) => {
                                        guard.in_flight_heavy = cnt;
                                        guard.in_flight_heavy_raw = raw;
                                        guard.active_heavy = active;
                                    }
                                    _ => {
                                        guard.aborted = true;
                                    }
                                }
                            } else if let Some(raw) = guard.in_flight_normal_raw.checked_sub(len) {
                                guard.in_flight_normal_raw = raw;
                            } else {
                                guard.aborted = true;
                            }
                            if !guard.aborted && idx >= guard.committed {
                                if is_heavy {
                                    match (
                                        guard.held_heavy.checked_add(1),
                                        guard.held_heavy_raw.checked_add(len),
                                    ) {
                                        (Some(cnt), Some(raw)) => {
                                            guard.held_heavy = cnt;
                                            guard.held_heavy_raw = raw;
                                            guard.held.insert(idx, outcome);
                                        }
                                        _ => {
                                            guard.aborted = true;
                                        }
                                    }
                                } else if let Some(raw) = guard.held_normal_raw.checked_add(len) {
                                    guard.held_normal_raw = raw;
                                    guard.held.insert(idx, outcome);
                                } else {
                                    guard.aborted = true;
                                }
                            }
                            cvar.notify_all();
                        }
                    }
                }));
            }

            let mut coordinator_abort = AbortOnDrop {
                state: &dispatch,
                cvar: &cvar,
                defused: false,
            };
            let mut committed = 0_usize;
            let mut commit_err: Option<CodecError> = None;
            'commit: while committed < end {
                let outcome = {
                    let mut guard = dispatch
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    loop {
                        if guard.aborted {
                            break 'commit;
                        }
                        if let Some(outcome) = guard.held.remove(&committed) {
                            let len = breps[committed].uncompressed_len;
                            if len >= HEAVY_HISTORY_BYTES {
                                match (
                                    guard.held_heavy.checked_sub(1),
                                    guard.held_heavy_raw.checked_sub(len),
                                ) {
                                    (Some(cnt), Some(raw)) => {
                                        guard.held_heavy = cnt;
                                        guard.held_heavy_raw = raw;
                                    }
                                    _ => {
                                        guard.aborted = true;
                                        cvar.notify_all();
                                        break 'commit;
                                    }
                                }
                            } else if let Some(raw) = guard.held_normal_raw.checked_sub(len) {
                                guard.held_normal_raw = raw;
                            } else {
                                guard.aborted = true;
                                cvar.notify_all();
                                break 'commit;
                            }
                            break outcome;
                        }
                        guard = cvar
                            .wait(guard)
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                    }
                };
                match outcome {
                    SlotOutcome::Done {
                        run,
                        work,
                        retained,
                        trace,
                    } if work <= budget.work
                        && retained <= budget.retained
                        && ctx.accept_trace(&trace) =>
                    {
                        match (
                            budget.work.checked_sub(work),
                            budget.retained.checked_sub(retained),
                            committed.checked_add(1),
                        ) {
                            (Some(next_work), Some(next_retained), Some(next_committed)) => {
                                budget.work = next_work;
                                budget.retained = next_retained;
                                histories.decoded.extend(run.decoded);
                                histories.given_up.extend(run.given_up);
                                histories.archive_keys.extend(run.archive_keys);
                                committed = next_committed;
                                let mut guard = dispatch
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                guard.committed = committed;
                                cvar.notify_all();
                            }
                            _ => {
                                commit_err = Some(CodecError::malformed(
                                    "F3D history budget or index arithmetic error",
                                ));
                                let mut guard = dispatch
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                guard.aborted = true;
                                cvar.notify_all();
                                break 'commit;
                            }
                        }
                    }
                    _ => {
                        let mut guard = dispatch
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        guard.aborted = true;
                        guard.held.clear();
                        cvar.notify_all();
                        break 'commit;
                    }
                }
            }
            {
                let mut guard = dispatch
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.aborted = true;
                guard.held.clear();
                cvar.notify_all();
            }
            coordinator_abort.defused = true;
            let mut panic_payload = None;
            for handle in handles {
                if let Err(payload) = handle.join() {
                    if panic_payload.is_none() {
                        panic_payload = Some(payload);
                    }
                }
            }
            if let Some(payload) = panic_payload {
                std::panic::resume_unwind(payload);
            }
            commit_err.map_or(Ok(committed), Err)
        });
        let committed = committed_res?;
        histories.read(
            ctx,
            scan,
            &breps[committed..],
            &mut budget,
            &snapshots,
            workers,
        )?;
        Ok(histories)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        container, decode_histories, unbound_histories_loss, Histories, HistoryBudget,
        MAX_HISTORY_BINDING_WORK,
    };
    use crate::test_support::{
        body_map_fixture::f3d_with_breps_and_design, history_stream::DesignScale,
        with_decode_context, zip_fixture::with_scan,
    };

    #[test]
    fn a_typed_frame_outside_the_payloads_yields_to_each_other_record_of_its_dimension() {
        use crate::design::test_support::{
            annotation_frame, typed_dimension_frame as typed, AnnotationFrameSpec,
        };

        let frame = typed::Frame {
            holding_companion: None,
            ..typed::Frame::default()
        };
        let alone = frame.decode_with(|inputs, headers, _| {
            let mut frames = Vec::new();
            super::add_typed_dimension_frames(
                inputs,
                headers,
                &mut frames,
                &[],
                [&[], &[]],
                &mut Vec::new(),
            )
            .unwrap();
            frames
        });
        assert_eq!(alone.len(), 1);
        assert_eq!(alone[0].governing_companion_record_index, typed::COMPANION);
        let beside_another = frame.decode_with(|inputs, headers, _| {
            let stream = cadmpeg_f3d_native::ids::native_stream(inputs.owners[0].id()).unwrap();
            let mut frames = vec![annotation_frame(&AnnotationFrameSpec {
                stream,
                typed: false,
                container: 31,
                governed_companion: typed::COMPANION,
                governing_owner: typed::OWNER,
                sketch: typed::SKETCH,
                member: typed::FIRST,
            })];
            super::add_typed_dimension_frames(
                inputs,
                headers,
                &mut frames,
                &[],
                [&[], &[]],
                &mut Vec::new(),
            )
            .unwrap();
            frames
        });
        assert_eq!(beside_another.len(), 1);
        assert_ne!(beside_another[0].id, alone[0].id);
    }

    #[test]
    fn history_runs_preserve_order_and_retry_at_the_serial_limits() {
        let stream = DesignScale {
            states: 12,
            bodies: 12,
            faces_per_body: 1,
            updates_per_state: 2,
        }
        .history_smbh();
        let archive = f3d_with_breps_and_design(
            &[
                ("BREP.first.smbh", &stream),
                ("BREP.other.smbh", &stream),
                ("BREP.third.smbh", &stream),
            ],
            &[],
            &[],
        );
        with_scan(&archive, |scan| {
            let read = |workers, budget| {
                with_decode_context(|ctx| {
                    let run = decode_histories(ctx, scan, budget, workers, &[]).unwrap();
                    (
                        run.decoded,
                        run.unbound,
                        ctx.retained_allowance(),
                        run.given_up.len(),
                    )
                })
            };
            let full = HistoryBudget {
                work: MAX_HISTORY_BINDING_WORK,
                retained: u64::MAX,
            };
            let mut serial = read(1, full);
            assert_eq!(serial.0.len(), 3);
            assert!(serial
                .0
                .iter()
                .all(|history| history.holds_state_headers_only()
                    && !history.changes.is_empty()
                    && history.cached_record_archive().is_none()
                    && history.tail_records().is_some()));
            assert_ne!(serial.0[0].id, serial.0[1].id);
            let one = with_decode_context(|ctx| {
                let mut left = full;
                let first = container::history_breps(scan).next().unwrap();
                Histories::default()
                    .read(
                        ctx,
                        scan,
                        &[first],
                        &mut left,
                        &std::collections::HashSet::new(),
                        1,
                    )
                    .unwrap();
                HistoryBudget {
                    work: full.work - left.work,
                    retained: full.retained - left.retained,
                }
            });
            assert!(one.work > 0 && one.retained > 0);
            let exact = HistoryBudget {
                work: 3 * one.work,
                retained: 3 * one.retained,
            };
            assert_eq!(read(1, exact), serial);
            let short_work = HistoryBudget {
                work: exact.work - 1,
                ..full
            };
            let short = read(1, short_work);
            assert_eq!(short.1.count(), 1);
            let loss = unbound_histories_loss(&short.1).expect("one unbound history");
            assert_eq!(
                loss.code,
                crate::loss::F3dLossCode::HistoryBindingWorkExceeded.kind()
            );
            assert!(
                loss.message.starts_with("1 ") && loss.message.contains("BREP.third.smbh"),
                "{}",
                loss.message
            );
            assert!(unbound_histories_loss(&serial.1).is_none());
            let short_bytes = HistoryBudget {
                retained: exact.retained - 1,
                ..full
            };
            let last_skipped = read(1, short_bytes);
            assert!(last_skipped.0[2].binding_budget_exceeded);
            let at_limit = read(1, one);
            assert_eq!(at_limit.0[0], serial.0[0]);
            assert!(at_limit.0[1].binding_budget_exceeded);
            let no_work = HistoryBudget { work: 0, ..full };
            let limited = read(1, no_work);
            assert_eq!(limited.1.count(), 3);
            let no_bytes = HistoryBudget {
                retained: 0,
                ..full
            };
            let skipped = read(1, no_bytes);
            assert!(skipped
                .0
                .iter()
                .all(|history| history.binding_budget_exceeded));
            for (budget, expected) in [
                (full, &serial),
                (exact, &serial),
                (short_work, &short),
                (short_bytes, &last_skipped),
                (one, &at_limit),
                (no_work, &limited),
                (no_bytes, &skipped),
            ] {
                for workers in [2, 4, 8, 16] {
                    assert_eq!(&read(workers, budget), expected);
                }
            }
            crate::history::discard_projection_caches(&mut serial.0);
            assert!(serial.0.iter().all(|h| h.changes.is_empty()
                && h.cached_record_archive().is_none()
                && h.tail_records().is_none()));
        });
    }

    #[test]
    fn streaming_decode_histories_matches_serial_under_mixed_limits() {
        let small = DesignScale {
            states: 6,
            bodies: 6,
            faces_per_body: 1,
            updates_per_state: 1,
        }
        .history_smbh();
        let large = DesignScale {
            states: 14,
            bodies: 14,
            faces_per_body: 1,
            updates_per_state: 2,
        }
        .history_smbh();
        let entries = [
            ("BREP.s00.smbh", small.as_slice()),
            ("BREP.l01.smbh", large.as_slice()),
            ("BREP.s02.smbh", small.as_slice()),
            ("BREP.s03.smbh", small.as_slice()),
            ("BREP.l04.smbh", large.as_slice()),
            ("BREP.s05.smbh", small.as_slice()),
            ("BREP.s06.smbh", small.as_slice()),
            ("BREP.l07.smbh", large.as_slice()),
            ("BREP.s08.smbh", small.as_slice()),
            ("BREP.s09.smbh", small.as_slice()),
            ("BREP.s10.smbh", small.as_slice()),
            ("BREP.s11.smbh", small.as_slice()),
        ];
        let archive = f3d_with_breps_and_design(&entries, &[], &[]);
        with_scan(&archive, |scan| {
            let read_with = |workers, budget| {
                with_decode_context(|ctx| {
                    let run = decode_histories(ctx, scan, budget, workers, &[]).unwrap();
                    (
                        run.decoded,
                        run.unbound,
                        ctx.retained_allowance(),
                        run.given_up.len(),
                    )
                })
            };
            let full = HistoryBudget {
                work: MAX_HISTORY_BINDING_WORK,
                retained: u64::MAX,
            };
            let serial_full = read_with(1, full);
            assert_eq!(serial_full.0.len(), entries.len());
            let total_used = with_decode_context(|ctx| {
                let mut left = full;
                let all: Vec<_> = container::history_breps(scan).collect();
                Histories::default()
                    .read(
                        ctx,
                        scan,
                        &all,
                        &mut left,
                        &std::collections::HashSet::new(),
                        1,
                    )
                    .unwrap();
                HistoryBudget {
                    work: full.work - left.work,
                    retained: full.retained - left.retained,
                }
            });
            let half_work = HistoryBudget {
                work: total_used.work / 2,
                ..full
            };
            let half_bytes = HistoryBudget {
                retained: total_used.retained / 2,
                ..full
            };
            let tight_work = HistoryBudget {
                work: total_used.work.saturating_sub(1),
                ..full
            };
            let tight_bytes = HistoryBudget {
                retained: total_used.retained.saturating_sub(1),
                ..full
            };
            for budget in [
                full,
                total_used,
                half_work,
                half_bytes,
                tight_work,
                tight_bytes,
            ] {
                let expected = read_with(1, budget);
                for workers in [2, 4, 8, 16] {
                    assert_eq!(read_with(workers, budget), expected);
                }
            }
            let read_with_entity_cap = |workers, cap| {
                let arena = cadmpeg_core::decode::DecodeArena::new();
                let mut policy = cadmpeg_core::decode::DecodePolicy::default();
                policy.limits.max_entities = cap;
                let ctx = cadmpeg_core::decode::DecodeContext::new(
                    &arena,
                    &policy,
                    cadmpeg_core::decode::DecodeDemand::everything(),
                );
                let run = decode_histories(&ctx, scan, full, workers, &[]).map(|run| {
                    (
                        run.decoded,
                        run.unbound,
                        ctx.retained_allowance(),
                        run.given_up.len(),
                    )
                });
                match run {
                    Ok(ok) => Ok(ok),
                    Err(err) => Err(err.to_string()),
                }
            };
            let cap = 256_u64;
            let expected_refusal = read_with_entity_cap(1, cap);
            assert!(expected_refusal.is_err());
            for workers in [2, 4, 8, 16] {
                assert_eq!(read_with_entity_cap(workers, cap), expected_refusal);
            }
        });
    }
}

#[cfg(test)]
thread_local! {
    static INJECTED_FAILURE: std::cell::Cell<Option<fn() -> CodecError>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn inject_failure(failure: fn() -> CodecError) {
    INJECTED_FAILURE.with(|slot| slot.set(Some(failure)));
}

pub(super) fn decode(inputs: DesignInputs<'_>) -> Result<DesignOutputs, CodecError> {
    #[cfg(test)]
    if let Some(failure) = INJECTED_FAILURE.with(std::cell::Cell::take) {
        return Err(failure());
    }
    let DesignInputs {
        ctx,
        scan,
        prereqs: settled,
        ref products,
        ref geometry,
    } = inputs;
    let prereqs = &*settled;
    let mut design = DesignNative {
        design_parameter_scopes: prereqs.design_parameter_scopes.clone(),
        design_record_headers: prereqs.record_headers(),
        ..DesignNative::default()
    };
    let mut assets = Vec::new();
    let mut losses = Vec::new();
    let workers = cadmpeg_core::parallelism();
    let spawn_pre = workers > 1;
    let history_workers = if spawn_pre {
        workers
            .checked_sub(1)
            .ok_or_else(|| CodecError::malformed("F3D history worker count underflow"))?
    } else {
        workers
    };
    let (history_res, pre_sketch_res) = cadmpeg_f3d_native::scoped::scope(|scope| {
        let pre = move || -> Result<_, CodecError> {
            let persistent_references =
                crate::design::decode::sketch::decode_persistent_references(scan)?;
            let lost_edge_references =
                crate::design::decode::sketch::decode_lost_edge_references(scan)?;
            let mut given_up_frames = Vec::new();
            let mut sketch_losses = Vec::new();
            let sketch_relations = crate::design::decode::sketch::decode_sketch_relations(
                scan,
                &prereqs.design_record_headers,
                &mut sketch_losses,
                &mut given_up_frames,
            )?;
            let crate::design::decode::sketch::DecodedSketchEntities {
                points: mut sketch_points,
                texts: sketch_texts,
                curve_identities: mut sketch_curve_identities,
                geometry_groups: sketch_geometry_groups,
            } = crate::design::decode::sketch::decode_sketch_entities(
                scan,
                &mut sketch_losses,
                &mut given_up_frames,
            )?;
            let mut sketch_surfaces =
                crate::design::decode::sketch::decode_sketch_surfaces(scan, &mut sketch_losses)?;
            let sketch_derivations =
                crate::design::decode::sketch_derivations::decode_sketch_derivations(
                    scan,
                    &mut sketch_losses,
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
                sketch_derivations,
                sketch_losses,
                design_body_bounds,
                given_up_frames,
            ))
        };
        let h_pre = spawn_pre.then(|| scope.spawn(pre));
        let history_res = decode_histories(
            ctx,
            scan,
            HistoryBudget {
                work: MAX_HISTORY_BINDING_WORK,
                retained: prereqs.history_retained_allowance,
            },
            history_workers,
            &prereqs.design_body_bindings,
        );
        let pre_sketch_res = h_pre.map_or_else(pre, |handle| {
            handle.join().unwrap_or_else(|_| {
                Err(CodecError::malformed(
                    "pre-history sketch decode thread failed",
                ))
            })
        });
        (history_res, pre_sketch_res)
    });
    let Histories {
        decoded: asm_histories,
        given_up: history_given_up,
        unbound: unbound_histories,
        archive_keys: history_archive_keys,
    } = history_res?;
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
        sketch_derivations,
        sketch_losses,
        pre_body_bounds,
        given_up_frames,
    ) = pre_sketch_res?;
    let roles = crate::design::parameter_roles::ParameterRoles::new(
        &settled.design_parameter_owners,
        &settled.design_parameter_scopes,
        settled
            .design_feature_timelines
            .as_deref()
            .unwrap_or_default(),
        &sketch_relations,
        &sketch_texts,
    );
    losses.extend(roles.settle(&mut settled.design_parameters));
    let prereqs = &*settled;
    let timelines = prereqs.feature_timelines().unwrap_or_default();
    let asm_histories = std::mem::take(&mut design.asm_histories);
    let (
        mut given_up,
        foot_origin_placements,
        timeline_scopes,
        mut own_names,
        mut scope_histories,
        mut inferred_histories,
        scope_history_losses,
        shell_wall_selections,
        surface_trim_operations,
        tails,
        mut form_cages,
        mut form_evidence,
        form_losses,
    ) = {
        let workers = cadmpeg_core::parallelism();
        let warm_targets: Vec<usize> = if workers > 1 {
            asm_histories
                .iter()
                .enumerate()
                .filter(|(_, h)| h.states().len() >= 128)
                .map(|(i, _)| i)
                .collect()
        } else {
            Vec::new()
        };
        let histories_ref = &asm_histories;
        let persistent_ids = &prereqs.design_persistent_identities;
        cadmpeg_f3d_native::scoped::scope(|scope| {
            let h_warm = (!warm_targets.is_empty()).then(|| {
                scope.spawn(|| {
                    Schedule::at_once(workers).map(warm_targets.len(), |i| {
                        let history = &histories_ref[warm_targets[i]];
                        if let Some(max_rank) = history.states().len().checked_sub(1) {
                            if max_rank > 0 && !history.has_checkpoints_through(max_rank) {
                                history.warm_checkpoints_streaming(max_rank, |_| {});
                            }
                        }
                    });
                })
            });
            let outcome = (|| -> Result<_, CodecError> {
                crate::history::scope_identities::bind(
                    &mut design.design_parameter_scopes,
                    persistent_ids,
                    histories_ref,
                );
                let (given_up_res, placements_res) = (
                    crate::design::decode::record::give_up_frames(ctx, scan, given_up_frames),
                    crate::design::decode::placement_construction::decode(ctx, scan),
                );
                let mut given_up = given_up_res?;
                given_up.extend(history_given_up);
                losses.extend(unbound_histories_loss(&unbound_histories));
                design.persistent_references = persistent_references;
                design.lost_edge_references = lost_edge_references;
                design.sketch_relations = sketch_relations;
                let placements = placements_res?;
                let untyped_placements = placements.untyped_loss();
                design.design_placement_constructions = placements.records;
                given_up.extend(crate::design::decode::record::give_up_frames(
                    ctx,
                    scan,
                    placements.given_up,
                )?);
                design.sketch_derivations = sketch_derivations;
                let RelatedDesignOutcome {
                    untyped_tracking_paths,
                    losses: profile_losses,
                    own_names,
                    given_up: related_given_up,
                    scope_histories,
                    inferred_histories,
                    scope_history_losses,
                    shell_wall_selections,
                } = extend_related_design_records(
                    ctx,
                    scan,
                    prereqs,
                    timelines,
                    geometry,
                    (&sketch_points, &sketch_curve_identities),
                    (&mut design, histories_ref),
                )?;
                given_up.extend(related_given_up);
                losses.extend(profile_losses);
                losses.extend(
                    crate::design::decode::operands::body_recipes::body_recipe_serialization_form_losses(
                        &design.design_body_recipe_operands,
                    ),
                );
                losses.extend(
                    crate::design::decode::operands::construction_groups::untyped_tracking_path_loss(
                        &untyped_tracking_paths,
                    ),
                );
                design.sketch_points = sketch_points;
                design.sketch_texts = sketch_texts;
                design.sketch_curve_identities = sketch_curve_identities;
                design.sketch_surfaces = sketch_surfaces;
                design.sketch_geometry_groups = sketch_geometry_groups;
                losses.extend(sketch_losses);
                losses.extend(crate::design::decode::placement_construction::coils::bind(
                    scan,
                    &mut design.design_parameter_scopes,
                    &design.design_record_headers,
                    &design.design_placement_constructions,
                )?);
                losses.extend(
                    crate::design::decode::placement_construction::joint_origins::bind(
                        &mut design.design_parameter_scopes,
                        &design.design_placement_constructions,
                    ),
                );
                losses.extend(untyped_placements);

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
                let work_headers =
                    crate::design::decode::operands::face_sources::indexed_operand_headers(
                        &design.design_record_headers,
                    );
                crate::design::decode::operands::work_constructions::bind_work_plane_input_selections(
                    scan,
                    &mut design.design_parameter_scopes,
                    &work_headers,
                    &prereqs.design_types,
                    &design.design_placement_constructions,
                    &prereqs.construction_recipes,
                )?;
                crate::design::decode::operands::work_constructions::bind_offset_plane_parent_selections(
                    scan,
                    &mut design.design_parameter_scopes,
                    &work_headers,
                    &prereqs.design_types,
                    &design.design_placement_constructions,
                )?;
                losses.extend(
                    crate::design::decode::placement_construction::work_planes::class_pair_inferred_axis_losses(
                        &design.design_parameter_scopes,
                        &design.design_placement_constructions,
                        &prereqs.design_work_plane_inferred_axes,
                    ),
                );
                losses.extend(
                    crate::design::decode::placement_construction::work_planes::bind_constructed_planes(
                        scan,
                        &mut design.design_parameter_scopes,
                        &prereqs.design_types,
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
                crate::design::decode::operands::work_constructions::bind_hole_location_sketch_points(
                    scan,
                    &mut design.design_parameter_scopes,
                    &work_headers,
                    &design.sketch_points,
                    &mut losses,
                )?;
                drop(work_headers);
                crate::design::decode::operands::extrude_selections::bind_extrude_selection_geometry(
                    &mut design.design_extrude_selection_members,
                    &design.design_extrude_selection_groups,
                    &design.design_parameter_scopes,
                    &design.sketch_points,
                    &design.sketch_curve_identities,
                );
                let dimension_inputs =
                    crate::design::decode::dimension_frames::DimensionDecodeInputs {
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
                let timeline_scopes =
                    crate::design::features::scope_ids(&design.design_parameter_scopes, timelines);
                let headers = &prereqs.design_entity_headers;
                let (dim_res, trims_res, configs_res, tails_res, forms_res) =
                    cadmpeg_f3d_native::scoped::scope(|inner| {
                        let scopes = &design.design_parameter_scopes;
                        let dim_inputs = &dimension_inputs;
                        let h_dim = (workers > 1).then(|| {
                            inner.spawn(move || -> Result<_, CodecError> {
                                let ((pairs, annotations), (presentations, groups)) =
                                    cadmpeg_f3d_native::scoped::join(
                                        workers >= 2,
                                        || {
                                            cadmpeg_f3d_native::scoped::join(
                                                workers >= 4,
                                                || frames::decode_dimension_locus_pairs(dim_inputs),
                                                || {
                                                    frames::decode_dimension_annotation_frames(
                                                        dim_inputs, headers,
                                                    )
                                                },
                                            )
                                        },
                                        || {
                                            cadmpeg_f3d_native::scoped::join(
                                                workers >= 3,
                                                || {
                                                    frames::decode_dimension_presentation_frames(
                                                        dim_inputs, headers,
                                                    )
                                                },
                                                || {
                                                    frames::decode_dimension_locus_groups(
                                                        dim_inputs, headers,
                                                    )
                                                },
                                            )
                                        },
                                    );
                                let pairs: cadmpeg_f3d_native::records::dimension_locus_arenas::DesignDimensionLocusPairs =
                                    pairs?.try_into().map_err(|error: String| {
                                        CodecError::malformed(format_args!("{error}"))
                                    })?;
                                let (mut annotations, past_a_position) = annotations?;
                                let mut dim_losses = Vec::new();
                                for (stream, count) in past_a_position {
                                    dim_losses.push(F3dLossCode::DimensionFrameIntervalAssumed.note(format!(
                                        "{count} annotated dimension frame(s) in {stream} are read across a Position scope without ordered references that stands between the frame and its parameter or parameter owner (f3d-open-items.md DR-4471)."
                                    )));
                                }
                                let presentations = presentations?;
                                let groups = groups?;
                                let null_pairs: cadmpeg_f3d_native::records::dimension_locus_arenas::DesignDimensionNullLocusPairs =
                                    crate::design::decode::dimension_frames::decode_dimension_null_locus_pairs(
                                        dim_inputs,
                                        &pairs,
                                        &groups,
                                    )?
                                    .try_into()
                                    .map_err(|error: String| CodecError::malformed(format_args!("{error}")))?;
                                add_typed_dimension_frames(
                                    dim_inputs,
                                    headers,
                                    &mut annotations,
                                    &presentations,
                                    [&pairs, &null_pairs],
                                    &mut dim_losses,
                                )?;
                                Ok((pairs, annotations, presentations, groups, null_pairs, dim_losses))
                            })
                        });
                        let h_trim = (workers > 1).then(|| {
                            inner.spawn(move || {
                                crate::design::decode::surface_trim::decode_surface_trim_operations(
                                    scan, scopes,
                                )
                            })
                        });
                        let configs_res = (|| -> Result<_, CodecError> {
                            let mut config_given_up = Vec::new();
                            let cfg = crate::design::configurations::decode_configurations(
                                ctx,
                                scan,
                                &mut config_given_up,
                            )?;
                            Ok((cfg, config_given_up))
                        })();
                        let tails_res =
                            crate::design::decode::body_reference_tails::decode(ctx, scan);
                        let forms_res = (|| -> Result<_, CodecError> {
                            let mut forms =
                                crate::design::feature_project::form_cages::FormProjection::new(
                                    scan,
                                );
                            let mut form_cages =
                                cadmpeg_f3d_native::history_records::fast_map::FastMap::default();
                            let mut form_evidence =
                                cadmpeg_f3d_native::history_records::fast_map::FastMap::default();
                            let mut form_losses = Vec::new();
                            for scope in scopes {
                                if scope.kind()
                                    != cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Form
                                    || !timeline_scopes.contains(&scope.id)
                                {
                                    continue;
                                }
                                let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)
                                    .and_then(|stream| {
                                        scan.design_stream_entry_for_scope(
                                            ContainerRole::Bulkstream,
                                            stream,
                                        )
                                        .map(|entry| entry.name.as_str())
                                    })
                                    .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
                                let record = crate::design::decode::record::DesignRecord::entity(
                                    stream,
                                    scope.record_index,
                                );
                                let record = usize::try_from(scope.byte_offset())
                                    .ok()
                                    .map_or(record, |offset| record.at(offset));
                                let Some(form) = crate::design::decode::record::recover(
                                    forms.read(
                                        ctx,
                                        scope,
                                        scopes,
                                        geometry.subds,
                                        &mut form_losses,
                                    ),
                                    &mut form_losses,
                                    cadmpeg_ir::unknown::part::Cause::Unreadable,
                                    record,
                                    format_args!(
                                        "Form scope record {} in {stream}",
                                        scope.record_index
                                    ),
                                )?
                                else {
                                    continue;
                                };
                                if let Some((construction, evidence)) = form {
                                    if let Some(cages) =
                                        crate::design::feature_project::form_cages::every_cage(
                                            &construction,
                                        )
                                    {
                                        form_cages.insert(scope.id.clone(), cages);
                                    }
                                    form_evidence.insert(scope.id.clone(), evidence);
                                }
                            }
                            Ok((form_cages, form_evidence, form_losses))
                        })();
                        let dim_res = match h_dim {
                            Some(h) => h.join().unwrap_or_else(|_| {
                                Err(CodecError::malformed("dimension frames decode failed"))
                            }),
                            None => (|| -> Result<_, CodecError> {
                                let pairs = frames::decode_dimension_locus_pairs(dim_inputs)?;
                                let (mut annotations, past_a_position) =
                                    frames::decode_dimension_annotation_frames(
                                        dim_inputs, headers,
                                    )?;
                                let presentations = frames::decode_dimension_presentation_frames(
                                    dim_inputs, headers,
                                )?;
                                let groups =
                                    frames::decode_dimension_locus_groups(dim_inputs, headers)?;
                                let pairs: cadmpeg_f3d_native::records::dimension_locus_arenas::DesignDimensionLocusPairs =
                                    pairs.try_into().map_err(|error: String| {
                                        CodecError::malformed(format_args!("{error}"))
                                    })?;
                                let mut dim_losses = Vec::new();
                                for (stream, count) in past_a_position {
                                    dim_losses.push(F3dLossCode::DimensionFrameIntervalAssumed.note(format!(
                                        "{count} annotated dimension frame(s) in {stream} are read across a Position scope without ordered references that stands between the frame and its parameter or parameter owner (f3d-open-items.md DR-4471)."
                                    )));
                                }
                                let null_pairs: cadmpeg_f3d_native::records::dimension_locus_arenas::DesignDimensionNullLocusPairs =
                                    crate::design::decode::dimension_frames::decode_dimension_null_locus_pairs(
                                        dim_inputs,
                                        &pairs,
                                        &groups,
                                    )?
                                    .try_into()
                                    .map_err(|error: String| CodecError::malformed(format_args!("{error}")))?;
                                add_typed_dimension_frames(
                                    dim_inputs,
                                    headers,
                                    &mut annotations,
                                    &presentations,
                                    [&pairs, &null_pairs],
                                    &mut dim_losses,
                                )?;
                                Ok((
                                    pairs,
                                    annotations,
                                    presentations,
                                    groups,
                                    null_pairs,
                                    dim_losses,
                                ))
                            })(),
                        };
                        let trims_res = match h_trim {
                            Some(h) => h.join().unwrap_or_else(|_| {
                                Err(CodecError::malformed("surface trim decode failed"))
                            }),
                            None => {
                                crate::design::decode::surface_trim::decode_surface_trim_operations(
                                    scan, scopes,
                                )
                            }
                        };
                        (dim_res, trims_res, configs_res, tails_res, forms_res)
                    });
                let (pairs, annotations, presentations, groups, null_pairs, dim_losses) = dim_res?;
                let surface_trim_operations = trims_res?;
                let (configurations, config_given_up) = configs_res?;
                let tails = tails_res?;
                let (form_cages, form_evidence, form_losses) = forms_res?;
                design.design_dimension_locus_pairs = pairs;
                design.design_dimension_annotation_frames = annotations;
                design.design_dimension_presentation_frames = presentations;
                design.design_dimension_locus_groups = groups;
                design.design_dimension_null_locus_pairs = null_pairs;
                losses.extend(dim_losses);
                settle_companion_payloads(prereqs, &mut design, &mut losses);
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
                    &mut losses,
                );
                design.design_body_bounds = pre_body_bounds;
                given_up.extend(config_given_up);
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
                losses.extend(crate::design::decode::sheet_metal_settings::assumptions(
                    &design.design_sheet_metal_settings,
                ));
                losses.extend(
                    crate::design::decode::operands::extrude_extent::report_missing_terminations(
                        &design.design_parameter_scopes,
                        &design.design_construction_operand_groups,
                    ),
                );
                Ok((
                    given_up,
                    foot_origin_placements,
                    timeline_scopes,
                    own_names,
                    scope_histories,
                    inferred_histories,
                    scope_history_losses,
                    shell_wall_selections,
                    surface_trim_operations,
                    tails,
                    form_cages,
                    form_evidence,
                    form_losses,
                ))
            })();
            if let Some(handle) = h_warm {
                drop(handle.join());
            }
            outcome
        })?
    };
    design.asm_histories = asm_histories;
    crate::history::sheet_metal::bind(
        &mut design.design_parameter_scopes,
        &design.design_edge_operands,
        &design.design_sheet_metal_settings,
        &design.asm_histories,
        &scope_histories,
    );
    crate::history::history_bodies::derived_base_snapshots(
        ctx,
        scan,
        &mut design.design_parameter_scopes,
        &design.asm_histories,
        &history_archive_keys,
        &prereqs.design_body_bindings,
        &mut losses,
    )?;
    for history in &mut design.asm_histories {
        history.release_selection_inputs();
        history.compact_record_archive();
    }
    for (stream, count) in crate::design::feature_project::scope_order::unplaced_positions(
        &design.design_parameter_scopes,
        timelines,
    ) {
        losses.push(F3dLossCode::FeaturePositionOrderAssumed.note(format!(
            "{count} Position scope(s) without ordered references in {stream} take no place in the feature order, because the stream has no timeline (f3d-open-items.md DR-4471)."
        )));
    }
    let ordinals = crate::design::features::ordinals(&design.design_parameter_scopes, timelines);
    crate::design::features::read(
        &design.design_parameter_scopes,
        &ordinals,
        &design.design_sketch_placements,
        &mut losses,
    );
    design.parameters = crate::design::parameters::read(
        &crate::design::parameters::Inputs {
            parameters: &prereqs.design_parameters,
            owners: &prereqs.design_parameter_owners,
            companions: &design.design_parameter_companions,
            scopes: &design.design_parameter_scopes,
            ordinals,
            annotation_frames: &design.design_dimension_annotation_frames,
            presentation_frames: &design.design_dimension_presentation_frames,
        },
        &mut losses,
    );
    losses.extend(
        crate::design::decode::operands::construction_groups::construction_closing_flag_losses(
            &design.design_construction_operand_groups,
        ),
    );
    losses.extend(
        crate::design::decode::operands::fillets::fixed_fillet_assignment_losses(
            &design.design_parameter_scopes,
            &design.design_construction_operand_groups,
            &design.design_edge_operands,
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
    let untyped_tails = tails.untyped_loss();
    design.design_body_reference_tails = tails.records;
    given_up.extend(crate::design::decode::record::give_up_frames(
        ctx,
        scan,
        tails.given_up,
    )?);
    losses.extend(untyped_tails);

    let indices = crate::design::decode::sheet_metal_settings::linked_record_indices(
        &design.design_sheet_metal_settings,
    );
    append_related_record_headers(scan, &mut design.design_record_headers, &indices)?;
    design.design_surface_trim_operations = surface_trim_operations;
    losses.extend(form_losses);
    for scope in &mut design.design_parameter_scopes {
        scope.form_evidence = form_evidence.remove(&scope.id);
        scope.form_cages = form_cages.remove(&scope.id).unwrap_or_default();
    }
    for scope in &mut design.design_parameter_scopes {
        if scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Decal
            && timeline_scopes.contains(&scope.id)
            && !design.design_decal_images.iter().any(|image| {
                scope.record_index == image.scope_record_index()
                    && cadmpeg_f3d_native::ids::native_stream(&scope.id)
                        == cadmpeg_f3d_native::ids::native_stream(&image.id)
            })
        {
            scope.decal_prefix = crate::design::decode::decal::scope_prefix(scan, scope)?;
        }
    }
    project_scope_images(
        &ScopeImages {
            ctx,
            scan,
            scopes: &design.design_parameter_scopes,
            timeline_scopes: &timeline_scopes,
            canvas: &design.design_canvas_images,
            decal: &design.design_decal_images,
            geometry_assets: geometry.assets,
        },
        &mut assets,
        &mut losses,
    )?;
    losses.extend(scope_history_losses);
    let mut edge_groups = crate::design::edge_resolve::group_edges::resolve(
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
        (&design.asm_histories, &scope_histories),
        &mut losses,
    );

    let scopes_ref = &design.design_parameter_scopes;
    let body_bindings_ref = &prereqs.design_body_bindings;
    let edge_operands_ref = &design.design_edge_operands;
    let edge_identities_ref = &design.design_edge_identity_operands;
    let boundaries_ref = &design.asm_face_boundaries;
    let sketch_features = crate::design::features::read(
        scopes_ref,
        &crate::design::features::ordinals(scopes_ref, timelines),
        &design.design_sketch_placements,
        &mut Vec::new(),
    );
    let sketch_placements = &design.design_sketch_placements;
    let sketch_points = &design.sketch_points;
    let sketch_curves = &design.sketch_curve_identities;
    let sketch_texts = &design.sketch_texts;
    let sketch_surfaces = &design.sketch_surfaces;
    let sketch_relations = &design.sketch_relations;
    let design_parameters = &prereqs.design_parameters;
    let design_owners = &prereqs.design_parameter_owners;
    let companions = &design.design_parameter_companions;
    let locus_pairs = &design.design_dimension_locus_pairs;
    let null_locus_pairs = &design.design_dimension_null_locus_pairs;
    let locus_groups = &design.design_dimension_locus_groups;
    let annotation_frames = &design.design_dimension_annotation_frames;
    let presentation_frames = &design.design_dimension_presentation_frames;
    let recipe_records = &design.design_dimension_recipe_records;
    let asm_histories_mut = &mut design.asm_histories;

    let (tail_res, sketch_result) = cadmpeg_f3d_native::scoped::join(
        cadmpeg_core::parallelism() > 1,
        || -> Result<_, CodecError> {
            let mut pre_group_losses = Vec::new();
            let fillet_bindings = crate::history::fillet_blends::bind_treatment_edges(
                &mut edge_groups.treatments,
                asm_histories_mut,
                &scope_histories,
            );
            pre_group_losses.extend(fillet_bindings.notes);
            inferred_histories.extend(
                fillet_bindings
                    .inferred_scope_histories
                    .iter()
                    .map(|(scope, _)| scope.clone()),
            );
            scope_histories.extend(fillet_bindings.inferred_scope_histories);
            crate::history::fragment_fallback::apply(
                &mut edge_groups.treatments,
                edge_operands_ref,
                edge_identities_ref,
                boundaries_ref,
                &mut pre_group_losses,
            );
            crate::history::tied_members::complete(
                &mut edge_groups.treatments,
                edge_operands_ref,
                edge_identities_ref,
                &fillet_bindings.replaced_edges,
                &mut pre_group_losses,
            );
            let edge_groups = edge_groups.into_groups();
            let mut ordinals = crate::design::features::ordinals(scopes_ref, timelines);
            crate::design::feature_project::linked_items::release_parts(
                &mut ordinals,
                scopes_ref,
                &scope_histories,
            );
            let producers = crate::design::stored_results::read(
                scopes_ref,
                timelines,
                &ordinals,
                &cadmpeg_f3d_native::records::bodies::by_entity::BodyRows::new(body_bindings_ref),
            );
            // A derived base group is one feature.
            for producer in &producers {
                let mut group = producer.group.iter().flatten();
                if group.any(|scope| inferred_histories.contains(&scope.id)) {
                    inferred_histories.insert(producer.scope.id.clone());
                }
            }
            let bound_outputs = crate::history::feature_outputs::bind_source_outputs(
                &producers,
                asm_histories_mut,
                geometry.bodies,
                &scope_histories,
                geometry.primary_brep,
                geometry.body_keys,
            )?;
            let changes = producers
                .iter()
                .zip(&bound_outputs.placements)
                .zip(&bound_outputs.intervals)
                .filter(|((producer, _), _)| {
                    !crate::design::features::suppressed(producer.scope, &mut Vec::new())
                })
                .filter_map(|((producer, placement), interval)| {
                    let scope = producer.scope;
                    let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)?;
                    let ordinal = *ordinals.positions.get(&(stream, scope.record_index))?;
                    let bodies = producer
                        .results
                        .as_deref()
                        .or_else(|| bound_outputs.bodies.get(&scope.id).map(Vec::as_slice))?;
                    let change = crate::history::body_history_tail::Change {
                        feature: &producer.id,
                        ordinal,
                        bodies,
                        placement: *placement,
                    };
                    Some(crate::history::body_history_tail::cover_interval(
                        change, interval,
                    ))
                })
                .flatten()
                .collect::<Vec<_>>();
            let tails = crate::history::body_history_tail::collect(
                &changes,
                asm_histories_mut,
                geometry.primary_brep,
            );
            for history in asm_histories_mut.iter_mut() {
                history.release_record_archive();
            }
            Ok((
                scope_histories,
                edge_groups,
                fillet_bindings.equal_radius_blend_groups,
                bound_outputs,
                pre_group_losses,
                tails,
            ))
        },
        || {
            let mut sketch_losses = Vec::new();
            let mut sketches = crate::design::sketches::read(
                ctx,
                &crate::design::sketches::Sources {
                    features: &sketch_features,
                    placements: sketch_placements,
                    foot_origin: &foot_origin_placements,
                    points: sketch_points,
                    curves: sketch_curves,
                    texts: sketch_texts,
                    surfaces: sketch_surfaces,
                    relations: sketch_relations,
                    parameters: design_parameters,
                    owners: design_owners,
                    companions,
                    pairs: locus_pairs,
                    null_pairs: null_locus_pairs,
                    groups: locus_groups,
                    annotation_frames,
                    presentation_frames,
                    recipe_records,
                    linear_tolerance: geometry.tolerances.linear.get(),
                },
                &mut sketch_losses,
            )?;
            let unprofiled = crate::design::sketch_project::close_profiles(
                ctx,
                &mut sketches.planar,
                &sketches.entities,
                geometry.tolerances.linear.get(),
            )?;
            Ok::<_, CodecError>((sketches, unprofiled, sketch_losses))
        },
    );
    let (
        scope_histories,
        edge_groups,
        equal_radius_blend_groups,
        mut bound_outputs,
        pre_group_losses,
        body_tails,
    ) = tail_res?;
    losses.extend(pre_group_losses);
    crate::design::edge_resolve::group_edges::bind(
        &mut design.design_construction_operand_groups,
        &crate::design::edge_resolve::group_edges::BindInputs {
            scopes: &design.design_parameter_scopes,
            histories: &design.asm_histories,
            scope_histories: &scope_histories,
            selected: &edge_groups,
            operands: &design.design_edge_operands,
            identities: &design.design_edge_identity_operands,
            equal_radius_blend_groups: &equal_radius_blend_groups,
        },
        &mut losses,
    );
    losses.extend(std::mem::take(&mut bound_outputs.losses));
    let shell_losses = crate::history::shell_walls::losses_from_selections(
        &shell_wall_selections,
        &design.design_construction_operand_groups,
        &design.design_face_operands,
    );
    design.body_history_tails = body_tails;
    let (sketches, unprofiled, sketch_losses) = sketch_result?;
    losses.extend(shell_losses);
    charge_unread_dimension_frames(
        scan,
        &design,
        &crate::design::dimensions::owners_of_stated_parameters(
            &prereqs.design_parameter_owners,
            &prereqs.design_parameters,
            &sketches.constraints,
            &sketches.spatial_constraints,
        ),
        &mut losses,
    )?;
    let unprofiled_at = losses.len();
    losses.extend(sketch_losses);
    let mut extrusions = crate::design::extrusions::read(
        ctx,
        &design.design_parameter_scopes,
        &crate::design::extrusions::Sources {
            timelines,
            groups: &design.design_construction_operand_groups,
            faces: &design.design_face_operands,
            placements: &design.design_sketch_placements,
            owners: &prereqs.design_parameter_owners,
            parameters: &prereqs.design_parameters,
        },
    )?;
    let group_places = crate::design::decode::operands::limit_places::read(
        scan,
        &design.design_parameter_scopes,
        &design.design_construction_operand_groups,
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
            places: &group_places.profiles,
        },
    );
    losses.extend(
        crate::design::sketch_text_extrude::bind_sketch_text_extrude_profiles(
            &mut extrusions,
            &design.sketch_text_extrude_candidates,
            &design.sketch_texts,
            &sketches.entities,
        ),
    );
    let profile_work = crate::design::geometry::ProfileGeometryWork::new();
    let entity_operands = Operands::of(&design.design_entity_selection_operands);
    let sketch_resolution = crate::design::profile_select::SketchProfileResolution {
        entities: &prereqs.design_entity_headers,
        histories: &design.asm_histories,
        scope_histories: &scope_histories,
        linear_tolerance: geometry.tolerances.linear.get(),
        angular_tolerance: geometry.tolerances.angular.get(),
        paths: crate::design::profile_select::EntitySelectionPathResolution {
            profile_curves: &design.design_profile_curve_selections,
            operands: &entity_operands,
            placements: &design.design_sketch_placements,
            curve_identities: &design.sketch_curve_identities,
            sketches: &sketches.planar,
            sketch_entities: &sketches.entities,
            spatial_sketches: &sketches.spatial,
            spatial_sketch_entities: &sketches.spatial_entities,
        },
    };
    let operand_headers = crate::design::decode::operands::face_sources::indexed_operand_headers(
        &design.design_record_headers,
    );
    let axis_lines = crate::design::decode::operands::axis_lines::read(
        scan,
        &design.design_parameter_scopes,
        &design.design_construction_operand_groups,
    )?;
    crate::design::revolutions::state_stored_lines(
        &mut revolutions,
        &design.design_parameter_scopes,
        &design.design_construction_operand_groups,
        (
            &design.design_entity_selection_operands,
            &prereqs.design_types,
        ),
        &axis_lines,
    );
    let bound = crate::design::profile_select::bind_sketch_selections_parallel(
        ctx,
        &profile_work,
        scan,
        (
            &mut design.design_construction_operand_groups,
            &operand_headers,
            &design.design_face_source_groups,
        ),
        &sketch_resolution,
        (&design.design_parameter_scopes, &mut revolutions),
    )?;
    losses.extend(bound.losses);
    let mut bound_profiles = bound.profiles;
    let bound_loft_sections = bound.loft_sections;
    crate::design::revolutions::bind_face_profiles(
        &mut revolutions,
        &design.design_construction_operand_groups,
        &design.design_face_operands,
    );
    let mut contradicted = HashSet::new();
    let (mesh_records_res, face_profile_losses_res) = {
        let scopes_ref = &design.design_parameter_scopes;
        let groups_ref = &ScopeGroups::of(&design.design_construction_operand_groups);
        let operands_ref = &Operands::of(&design.design_face_operands);
        let histories_ref = &design.asm_histories;
        let scope_hist_ref = &scope_histories;
        let timeline_ref = &timeline_scopes;
        let lin_tol = geometry.tolerances.linear.get();
        let ang_tol = geometry.tolerances.angular.get();
        let revol_mut = &mut revolutions;
        let extrude_mut = &mut extrusions;
        let contra_mut = &mut contradicted;
        if cadmpeg_core::parallelism() > 1 {
            cadmpeg_f3d_native::scoped::scope(|scope| {
                let h_revolve = scope.spawn(move || {
                    crate::history::revolve_profile::orient_face_profiles(
                        revol_mut,
                        scope_hist_ref,
                        histories_ref,
                        (lin_tol, ang_tol),
                    );
                });
                let mesh_records_res = crate::design::decode::mesh_operations::read(
                    ctx,
                    scan,
                    scopes_ref,
                    timeline_ref,
                );
                let face_profile_losses_res =
                    crate::design::profile_select::face_profile_sets::bind_extrude_face_profile_sets(
                        extrude_mut,
                        &crate::design::profile_select::face_profile_sets::FaceProfileSetResolution {
                            groups: groups_ref,
                            operands: operands_ref,
                            histories: histories_ref,
                            scope_histories: scope_hist_ref,
                            linear_tolerance: lin_tol,
                            ctx,
                        },
                        contra_mut,
                    );
                drop(h_revolve.join());
                (mesh_records_res, face_profile_losses_res)
            })
        } else {
            let mesh_records_res =
                crate::design::decode::mesh_operations::read(ctx, scan, scopes_ref, timeline_ref);
            let face_profile_losses_res =
                crate::design::profile_select::face_profile_sets::bind_extrude_face_profile_sets(
                    extrude_mut,
                    &crate::design::profile_select::face_profile_sets::FaceProfileSetResolution {
                        groups: groups_ref,
                        operands: operands_ref,
                        histories: histories_ref,
                        scope_histories: scope_hist_ref,
                        linear_tolerance: lin_tol,
                        ctx,
                    },
                    contra_mut,
                );
            crate::history::revolve_profile::orient_face_profiles(
                revol_mut,
                scope_hist_ref,
                histories_ref,
                (lin_tol, ang_tol),
            );
            (mesh_records_res, face_profile_losses_res)
        }
    };
    crate::design::revolutions::orient(
        &mut revolutions,
        &design.design_construction_operand_groups,
        &sketch_resolution,
    );
    let mesh_records = mesh_records_res?;
    let mut face_profile_losses = face_profile_losses_res?;
    crate::history::profile_own_faces::bind(
        ctx,
        &mut extrusions,
        &mut crate::history::profile_own_faces::Inputs {
            groups: &design.design_construction_operand_groups,
            operands: &mut design.design_face_operands,
            own_names: &mut own_names,
            histories: &design.asm_histories,
            scope_histories: &scope_histories,
            contradicted: &contradicted,
            linear_tolerance: geometry.tolerances.linear.get(),
            angular_tolerance: geometry.tolerances.angular.get(),
        },
        &mut face_profile_losses,
    )?;
    losses.extend(face_profile_losses);
    crate::design::profile_select::absent_curves::bind_absent_profile_curves(
        scan,
        &mut extrusions,
        &design.design_construction_operand_groups,
        &design.design_profile_curve_selections,
        &design.sketch_curve_identities,
    )?;
    crate::design::decode::operands::limit_places::bind_extrude_profiles(
        &mut extrusions,
        &design.design_construction_operand_groups,
        &group_places.profiles,
    );
    losses.extend(
        crate::design::profile_select::bind_extrude_profile_selections(
            &mut extrusions,
            &crate::design::profile_select::ExtrudeBindInputs {
                groups: &design.design_extrude_selection_groups,
                members: &design.design_extrude_selection_members,
                sketches: &sketches.planar,
                curve_resolution: &crate::design::profile_select::SketchCurveSelectionResolution {
                    groups: &design.design_construction_operand_groups,
                    paths: crate::design::profile_select::EntitySelectionPathResolution {
                        profile_curves: &design.design_profile_curve_selections,
                        operands: &entity_operands,
                        placements: &design.design_sketch_placements,
                        curve_identities: &design.sketch_curve_identities,
                        sketches: &sketches.planar,
                        sketch_entities: &sketches.entities,
                        spatial_sketches: &sketches.spatial,
                        spatial_sketch_entities: &sketches.spatial_entities,
                    },
                },
                resolution: crate::design::profile_select::ExtrudeProfileResolution {
                    entities: &sketches.entities,
                    spatial_sketches: &sketches.spatial,
                    spatial_entities: &sketches.spatial_entities,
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
    losses.extend(profile_work.losses());
    let profile_normals = crate::history::extrude_target::across_travel::ProfileSources {
        sketches: &sketches.planar,
        placements: &design.design_sketch_placements,
        groups: &design.design_construction_operand_groups,
        naming_spaces: &prereqs.design_component_naming_spaces,
        types: &prereqs.design_types,
        components: &crate::history::extrude_target::across_travel::owning_components(
            scan,
            &extrusions,
            &design.design_parameter_scopes,
            &prereqs.design_types,
        )?,
    }
    .normals(&extrusions, &design.design_parameter_scopes);
    let unprofiled = crate::design::profile_select::unprofiled_region_losses(
        ctx,
        unprofiled,
        &sketches.planar,
        &sketches.entities,
        geometry.tolerances.linear.get(),
    )?;
    losses.splice(
        unprofiled_at..unprofiled_at,
        crate::design::profile_select::unprofiled_curve_losses(
            unprofiled,
            &extrusions,
            &sketches.entities,
        ),
    );
    let withdrawn = crate::history::extrude_target::other_component::withdraw(
        &mut design.design_face_operands,
        &design.design_construction_operand_groups,
        &group_places.limits,
    );
    let other_components = crate::history::extrude_target::other_component::Inputs {
        sketches: &sketches.planar,
        groups: &design.design_construction_operand_groups,
        places: &group_places.limits,
        withdrawn: &withdrawn,
        naming_spaces: &prereqs.design_component_naming_spaces,
        scopes: &design.design_parameter_scopes,
        timelines,
        histories: &design.asm_histories,
        scope_histories: &scope_histories,
        linear_tolerance: geometry.tolerances.linear.get(),
        angular_tolerance: geometry.tolerances.angular.get(),
    };
    let vertex_names = crate::design::decode::operands::datum_inputs::limit_vertices(
        ctx,
        scan,
        &group_places.limits,
        crate::design::decode::operands::datum_inputs::DatumInputRecords {
            headers: &design.design_record_headers,
            groups: &design.design_construction_operand_groups,
            recipes: &prereqs.construction_recipes,
            sketch_points: &[],
            types: &prereqs.design_types,
            decals: &[],
            bodies: &[],
        },
    )?;
    let profile_faces = crate::history::extrude_target::other_component::profile::bind(
        &mut extrusions,
        &mut design.design_face_operands,
        &group_places.recipe_profiles,
        &other_components,
        &mut losses,
    )?;
    let limit_places = crate::history::extrude_target::other_component::confirm(
        &extrusions,
        &mut design.design_face_operands,
        &other_components,
        &mut losses,
    )?;
    let other_components = crate::history::extrude_target::other_component::Inputs {
        places: &limit_places,
        ..other_components
    };
    let mut limits = crate::history::extrude_target::Inputs {
        groups: &design.design_construction_operand_groups,
        places: &limit_places,
        operands: &mut design.design_face_operands,
        own_names: &mut own_names,
        histories: &design.asm_histories,
        scope_histories: &scope_histories,
        linear_tolerance: geometry.tolerances.linear.get(),
        angular_tolerance: geometry.tolerances.angular.get(),
    };
    let bound_faces =
        crate::history::limit_face::bind(&extrusions, &sketches.planar, &mut limits, &mut losses)?;
    losses.extend(crate::history::start_face::bind(
        &extrusions,
        &sketches.planar,
        &mut limits,
    ));
    let (mut targets, target_losses) = crate::history::extrude_target::bind(
        &extrusions,
        &sketches.planar,
        &profile_normals,
        &mut limits,
    )?;
    losses.extend(crate::history::face_operand_history::OwnNameFace::charge(
        &own_names,
        &design.design_face_operands,
    ));
    losses.extend(crate::history::limit_face::BoundFace::charge(
        &bound_faces,
        &design.design_face_operands,
    ));
    losses.extend(target_losses);
    crate::history::extrude_faces::bind(
        &extrusions,
        &sketches.planar,
        &mut crate::history::extrude_faces::Inputs {
            resolution: crate::design::face_resolve::ExtrudeFaceResolution {
                places: &OperandPlaces::of(&design.design_face_operands),
                faces: geometry.faces,
                surfaces: geometry.surfaces,
                groups: &design.design_construction_operand_groups,
                operands: &mut design.design_face_operands,
                linear_tolerance: geometry.tolerances.linear.get(),
                angular_tolerance: geometry.tolerances.angular.get(),
            },
            targets: &targets,
            histories: &design.asm_histories,
            scope_histories: &scope_histories,
        },
    )?;
    losses.extend(crate::history::former_start::bind(
        &extrusions,
        &sketches.planar,
        &mut crate::history::former_start::Inputs {
            groups: &design.design_construction_operand_groups,
            places: &limit_places,
            operands: &mut design.design_face_operands,
            histories: &design.asm_histories,
            scope_histories: &scope_histories,
            linear_tolerance: geometry.tolerances.linear.get(),
            angular_tolerance: geometry.tolerances.angular.get(),
        },
        &mut targets,
    )?);
    let limit_faces = crate::history::extrude_target::other_component::bind(
        &extrusions,
        &mut design.design_face_operands,
        &other_components,
        &mut losses,
    )?;
    let limit_vertices = crate::history::extrude_target::other_component::vertex::bind(
        &extrusions,
        &design.design_face_operands,
        &vertex_names,
        &other_components,
    )?;
    let opposed_normals = crate::history::extrude_target::opposed_normal::read(
        scan,
        &extrusions,
        &crate::history::extrude_target::opposed_normal::Inputs {
            groups: &design.design_construction_operand_groups,
            placements: &design.design_sketch_placements,
            sketches: &sketches.planar,
            histories: &design.asm_histories,
            scope_histories: &scope_histories,
            linear_tolerance: geometry.tolerances.linear.get(),
            angular_tolerance: geometry.tolerances.angular.get(),
        },
    )?;
    let trimmed =
        crate::design::trimmed_regions::TrimmedRegions::within(geometry.tolerances.linear.get());
    let selection_work = crate::design::geometry::ProfileGeometryWork::new();
    let mut selected = crate::history::swept_selections::read(
        (&extrusions, &targets),
        &revolutions,
        &crate::history::swept_selections::Sources {
            scopes: &design.design_parameter_scopes,
            groups: &design.design_construction_operand_groups,
            faces: &design.design_face_operands,
            bodies: &design.design_body_recipe_operands,
            sketches: &sketches.planar,
            spatial_sketches: &sketches.spatial,
            entities: &sketches.entities,
            trimmed: &trimmed,
            linear_tolerance: geometry.tolerances.linear.get(),
            work: &selection_work,
        },
    );
    selected.drop_faces(|group| {
        crate::history::extrude_target::other_component::is_elsewhere(group, &limit_places)
    });
    losses.extend(
        crate::design::decode::operands::sketch_profiles::sketchless_profile_selection_losses(
            scan,
            &design.design_parameter_scopes,
            &design.design_construction_operand_groups,
            &operand_headers,
            &extrusions,
        )?,
    );
    let mut sketchless = crate::design::decode::operands::sketch_profiles::sketchless_profiles(
        ctx,
        scan,
        &design.design_construction_operand_groups,
        &design.design_record_headers,
        &extrusions,
    )?;
    sketchless.extend(
        crate::design::decode::operands::sketch_profiles::unregistered_sketch_profiles(
            scan,
            &design.design_construction_operand_groups,
            &design.design_profile_curve_selections,
            &prereqs.design_entity_headers,
            &extrusions,
        )?,
    );
    crate::history::extrude_target::absent_sketch::component_turn::drop_turned(
        scan,
        &mut sketchless,
        &crate::history::extrude_target::absent_sketch::component_turn::Sources {
            scopes: &design.design_parameter_scopes,
            types: &prereqs.design_types,
            naming_spaces: &prereqs.design_component_naming_spaces,
            occurrences: &prereqs.design_component_occurrences,
        },
    )?;
    let cap_profiles = crate::history::extrude_target::absent_sketch::read(
        &extrusions,
        &sketchless,
        &crate::history::extrude_target::absent_sketch::Inputs {
            histories: &design.asm_histories,
            scope_histories: &scope_histories,
            linear_tolerance: geometry.tolerances.linear.get(),
            angular_tolerance: geometry.tolerances.angular.get(),
        },
    );
    losses.retain(|loss| !cap_profiles.iter().any(|read| read.settles(loss)));
    losses.extend(
        cap_profiles
            .iter()
            .flat_map(crate::history::extrude_target::absent_sketch::CapProfile::losses),
    );
    let member_records = crate::design::decode::operands::native_profiles::MemberRecords {
        groups: &design.design_construction_operand_groups,
        faces: &design.design_face_operands,
        edges: &design.design_edge_operands,
        bodies: &design.design_body_recipe_operands,
        curves: &design.design_profile_curve_selections,
        entities: &design.design_entity_selection_operands,
        placements: &design.design_sketch_placements,
    };
    crate::design::decode::operands::native_profiles::charge_native_profiles(
        extrusions.iter().filter(|extrusion| {
            !profile_faces
                .iter()
                .any(|(id, _)| *id == extrusion.scope.id)
                && !cap_profiles.iter().any(|read| read.is_of(extrusion.scope))
        }),
        &member_records,
        &mut losses,
    );
    losses.extend(
        crate::design::decode::operands::native_profiles::unstated_sweep_profile_losses(
            &design.design_parameter_scopes,
            &member_records,
            &crate::design::decode::operands::native_profiles::SketchOperands {
                scan,
                headers: &operand_headers,
                entities: &prereqs.design_entity_headers,
            },
        )?,
    );
    drop(operand_headers);
    for scope in &mut design.design_parameter_scopes {
        scope.output_bodies = bound_outputs.bodies.remove(&scope.id).unwrap_or_default();
        scope.unbound_outputs = bound_outputs.unbound.remove(&scope.id).unwrap_or_default();
        scope.history_inferred = inferred_histories.contains(&scope.id);
        if timeline_scopes.contains(&scope.id) {
            continue;
        }
        if let Some(source) = &mut scope.derived_base_source {
            source.snapshot = None;
        }
    }
    selected.state(
        &mut design.design_parameter_scopes,
        &mut design.design_construction_operand_groups,
    );
    crate::history::extrude_target::other_component::vertex::state(
        &mut design.design_parameter_scopes,
        limit_vertices,
    );
    crate::history::extrude_target::other_component::state(
        &mut design.design_parameter_scopes,
        limit_faces,
    );
    crate::history::extrude_target::other_component::profile::state(
        &mut design.design_parameter_scopes,
        profile_faces,
    );
    crate::history::extrude_target::opposed_normal::state(
        &mut design.design_parameter_scopes,
        opposed_normals,
    );
    crate::design::decode::operands::limit_places::combine_tools::bind(
        scan,
        &mut design.design_parameter_scopes,
        &design.design_body_recipe_operands,
    )?;
    crate::history::extrude_target::absent_sketch::state(
        &mut design.design_parameter_scopes,
        cap_profiles,
    );
    crate::design::decode::operands::limit_places::state_profiles(
        &mut design.design_parameter_scopes,
        &design.design_construction_operand_groups,
        group_places.profiles,
    );
    losses.extend(mesh_records.losses);
    let mut sources = mesh_records
        .sources
        .into_iter()
        .collect::<cadmpeg_f3d_native::history_records::fast_map::FastMap<_, _>>();
    let mut tessellations = mesh_records
        .tessellations
        .into_iter()
        .collect::<cadmpeg_f3d_native::history_records::fast_map::FastMap<_, _>>(
    );
    let mut operations = mesh_records
        .operations
        .into_iter()
        .collect::<cadmpeg_f3d_native::history_records::fast_map::FastMap<_, _>>();
    for scope in &mut design.design_parameter_scopes {
        scope.mesh_operation = operations.remove(&scope.id);
        scope.mesh_sources = sources.remove(&scope.id).unwrap_or_default();
        scope.mesh_tessellation = tessellations.remove(&scope.id);
    }
    losses.extend(crate::design::profile_select::separate_operands::read(
        &design.design_parameter_scopes,
        &crate::design::profile_select::EntitySelectionPathResolution {
            profile_curves: &design.design_profile_curve_selections,
            operands: &Operands::of(&design.design_entity_selection_operands),
            placements: &design.design_sketch_placements,
            curve_identities: &design.sketch_curve_identities,
            sketches: &sketches.planar,
            sketch_entities: &sketches.entities,
            spatial_sketches: &sketches.spatial,
            spatial_sketch_entities: &sketches.spatial_entities,
        },
        [
            geometry.tolerances.linear.get(),
            geometry.tolerances.angular.get(),
        ],
        &selection_work,
        ctx,
        &mut bound_profiles,
    )?);
    losses.extend(crate::history::swept_selections::bind_operand_regions(
        &mut design.design_parameter_scopes,
        &crate::history::swept_selections::OperandSources {
            groups: &design.design_construction_operand_groups,
            faces: &design.design_face_source_groups,
            profiles: &bound_profiles,
            loft_sections: &bound_loft_sections,
            placements: &design.design_sketch_placements,
            curves: &design.sketch_curve_identities,
            sketches: &sketches.planar,
            spatial_sketches: &sketches.spatial,
            entities: &sketches.entities,
            trimmed: &trimmed,
            linear_tolerance: geometry.tolerances.linear.get(),
            work: &selection_work,
        },
    ));
    losses.extend(selection_work.losses());
    crate::history::binding_histories::bind_tail_history_sweep(
        ctx,
        crate::history::binding_histories::TailHistoryInputs {
            trim_operations: &mut design.design_surface_trim_operations,
            scopes: &mut design.design_parameter_scopes,
            face_operands: &mut design.design_face_operands,
            groups: &design.design_construction_operand_groups,
            edge_operands: &design.design_edge_operands,
            edge_identities: &design.design_edge_identity_operands,
            entity_operands: &design.design_entity_selection_operands,
            histories: &design.asm_histories,
            scope_histories: &scope_histories,
        },
    )?;
    crate::history::feature_outputs::state_inserted_body_kinds(
        &mut design.design_parameter_scopes,
        &design.asm_histories,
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
    crate::design::position::bind_occurrences(
        &mut design.design_parameter_scopes,
        &occurrence_paths,
    );
    losses.extend(crate::history::combine_tools::tool_occurrence_losses(
        &design.design_body_recipe_operands,
        &prereqs.design_component_naming_spaces,
        &prereqs.design_component_occurrences,
        products.occurrences,
    ));
    losses.extend(crate::design::components::placed::read(
        &mut design.design_parameter_scopes,
        &timeline_scopes,
        &crate::design::components::placed::Sources {
            references: prereqs
                .xref_table()
                .map_or(&[], |table| table.references.as_slice()),
            paths: &occurrence_paths,
            carriers: &prereqs.design_component_occurrences,
            occurrences: products.occurrences,
        },
    ));
    let phase_one_headers = prereqs
        .design_record_headers
        .iter()
        .chain(&prereqs.design_owner_record_headers)
        .map(|header| header.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    design
        .design_record_headers
        .retain(|header| !phase_one_headers.contains(header.id.as_str()));
    design.scope_histories = scope_histories;
    design.inactive_outputs = bound_outputs.inactive;
    Ok(DesignOutputs {
        tail_nodes: Some(tails.nodes),
        native: design,
        assets,
        sketches,
        losses,
        given_up,
    })
}

pub(super) fn scope_related_indices(
    scopes: &[cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
) -> Vec<(String, u32)> {
    collect_related_indices(scopes.iter().flat_map(|scope| {
        let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id).unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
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
                    .flat_map(cadmpeg_f3d_native::records::feature::occurrence_transfer::DesignOccurrenceTransfer::record_indices),
            )
            .chain(scope.occurrence_transfer_intent.iter().flat_map(|intent| {
                [
                    intent.relation_record_index,
                    intent.occurrence_record_index,
                    intent.component_record_index.and_then(|index| u32::try_from(index).ok()),
                    intent.source_owner_component_record_index,
                    intent.target_owner_component_record_index,
                    intent.target_owner_collection_record_index,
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
    owners: &[cadmpeg_f3d_native::records::parameters::DesignParameterOwner],
) -> Vec<(String, u32)> {
    collect_related_indices(owners.iter().flat_map(|owner| {
        let stream = cadmpeg_f3d_native::ids::native_stream(owner.id())
            .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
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

struct RelatedDesignOutcome {
    untyped_tracking_paths: NamedRecords,
    losses: Vec<LossNote>,
    own_names: Vec<crate::history::face_operand_history::OwnNameFace>,
    given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    scope_histories: HashMap<String, String>,
    /// The scopes whose history in `scope_histories` is an inference.
    inferred_histories: std::collections::HashSet<String>,
    scope_history_losses: Vec<LossNote>,
    shell_wall_selections: Vec<crate::history::shell_walls::ShellWallSelection>,
}

fn charge_unread_dimension_frames(
    scan: &ContainerScan,
    design: &DesignNative,
    stated_owners: &HashSet<(&str, u32)>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let read = design
        .design_dimension_annotation_frames
        .iter()
        .map(|frame| (frame.id.as_str(), frame.byte_offset()))
        .chain(
            design
                .design_dimension_presentation_frames
                .iter()
                .map(|frame| (frame.id.as_str(), frame.byte_offset)),
        )
        .chain(
            design
                .design_dimension_locus_pairs
                .iter()
                .chain(design.design_dimension_null_locus_pairs.iter())
                .map(|pair| (pair.id.as_str(), pair.byte_offset())),
        )
        .chain(
            design
                .design_dimension_locus_groups
                .iter()
                .map(|group| (group.id.as_str(), group.byte_offset)),
        )
        .filter_map(|(id, offset)| Some((cadmpeg_f3d_native::ids::native_stream(id)?, offset)))
        .collect();
    for (stream, offsets) in frames::unread_dimension_frames(scan, &read, stated_owners)? {
        let Some(first) = offsets.first() else {
            continue;
        };
        losses.push(F3dLossCode::DimensionFrameUnread.note(format!(
            "{} sketch dimension frame(s) in {stream}, the first at byte offset {first}, have no dimension record, and no constraint states their parameter; what they measure is not stated.",
            offsets.len()
        )));
    }
    Ok(())
}

fn add_typed_dimension_frames(
    inputs: &frames::DimensionDecodeInputs<'_>,
    headers: &[DesignEntityHeader],
    annotations: &mut Vec<DesignDimensionAnnotationFrame>,
    presentations: &[DesignDimensionPresentationFrame],
    pairs: [&[DesignDimensionLocusPair]; 2],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let stated = frames::typed::companions_of_other_records(annotations, presentations, pairs);
    let typed = frames::typed::decode_typed_dimension_frames(inputs, headers, &stated, losses)?;
    annotations.extend(typed);
    annotations.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

fn settle_companion_payloads(
    prereqs: &ProductPrereqs,
    design: &mut DesignNative,
    losses: &mut Vec<LossNote>,
) {
    use crate::design::decode::parameters as companions;

    let bounds = frames::CompanionBounds::new(
        &prereqs.design_parameters,
        &prereqs.design_parameter_owners,
        &design.design_parameter_scopes,
        &design.design_record_headers,
    );
    let recipes = prereqs.construction_recipes.iter();
    let annotations = frames::typed::payload_followers(&design.design_dimension_annotation_frames);
    let pairs = design.design_dimension_locus_pairs.iter();
    let null_pairs = design.design_dimension_null_locus_pairs.iter();
    let groups = design.design_dimension_locus_groups.iter();
    let followers = recipes
        .map(|recipe| (recipe.id.as_str(), recipe.byte_offset))
        .chain(annotations)
        .chain(pairs.map(|pair| (pair.id.as_str(), pair.byte_offset())))
        .chain(null_pairs.map(|pair| (pair.id.as_str(), pair.byte_offset())))
        .chain(groups.map(|group| (group.id.as_str(), group.byte_offset)));
    design.design_parameter_companions = companions::end_payloads_at_a_position(
        std::mem::take(&mut design.design_parameter_companions),
        &bounds,
        followers,
    );
    for (stream, passing) in
        companions::companions_past_a_parameter(&design.design_parameter_companions, &bounds)
    {
        losses.push(F3dLossCode::ParameterCompanionPayloadAssumed.note_records(
            &passing,
            &format!("parameter companion(s) in {stream} keep the records after a parameter with the null owner in their payload (f3d-open-items.md DR-4322)."),
        ));
    }
    for (stream, passing) in
        companions::companions_past_a_position(&design.design_parameter_companions, &bounds)
    {
        losses.push(F3dLossCode::ParameterCompanionPayloadAssumed.note_records(
            &passing,
            &format!("parameter companion(s) in {stream} keep a Position scope without ordered references and the records after it in their payload (f3d-open-items.md DR-4471)."),
        ));
    }
}

fn extend_related_design_records(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    prereqs: &ProductPrereqs,
    timelines: &[DesignFeatureTimeline],
    geometry: &DesignGeometry<'_>,
    (sketch_points, sketch_curve_identities): (
        &[cadmpeg_f3d_native::records::sketch_geometry::SketchPoint],
        &[cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity],
    ),
    (design, asm_histories): (&mut DesignNative, &[AsmHistory]),
) -> Result<RelatedDesignOutcome, CodecError> {
    let indices = collect_related_indices(design.sketch_relations.iter().flat_map(|relation| {
        let scope = cadmpeg_f3d_native::ids::native_stream(&relation.id)
            .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
        relation
            .all_member_indices()
            .map(move |record_index| (scope, record_index))
    }));
    append_related_record_headers(scan, &mut design.design_record_headers, &indices)?;
    let indices = owner_related_indices(&prereqs.design_parameter_owners);
    append_related_record_headers(scan, &mut design.design_record_headers, &indices)?;
    let companion_headers = crate::design::decode::operands::face_sources::indexed_operand_headers(
        &design.design_record_headers,
    );
    let (companions, unread_companions) = if cadmpeg_core::parallelism() > 1 {
        let owners = &prereqs.design_parameter_owners;
        let headers = &companion_headers;
        let types = &prereqs.design_types;
        let scopes = &design.design_parameter_scopes;
        let entity_headers = &prereqs.design_entity_headers;
        let (companions, face_sources, canvas, decal) =
            cadmpeg_f3d_native::scoped::scope(|scope| {
                let h_comp = scope.spawn(move || {
                    crate::design::decode::parameters::decode_parameter_companions(
                        scan, owners, headers,
                    )
                });
                let h_canvas = scope.spawn(move || {
                    crate::design::decode::canvas::decode_canvas_images(scan, scopes)
                });
                let h_decal = scope.spawn(move || {
                    crate::design::decode::decal::decode_decal_images(scan, scopes, types)
                });
                let face_sources =
                    crate::design::decode::operands::face_sources::decode_face_source_groups(
                        ctx,
                        scan,
                        types,
                        scopes,
                        entity_headers,
                    );
                (
                    h_comp
                        .join()
                        .unwrap_or_else(|_| Err(CodecError::malformed("companion decode failed"))),
                    face_sources,
                    h_canvas.join().unwrap_or_else(|_| {
                        Err(CodecError::malformed("canvas image decode failed"))
                    }),
                    h_decal.join().unwrap_or_else(|_| {
                        Err(CodecError::malformed("decal image decode failed"))
                    }),
                )
            });
        let (companions, unread_companions) = companions?;
        design.design_face_source_groups = face_sources?;
        design.design_canvas_images = canvas?;
        design.design_decal_images = decal?;
        (companions, unread_companions)
    } else {
        let companions = crate::design::decode::parameters::decode_parameter_companions(
            scan,
            &prereqs.design_parameter_owners,
            &companion_headers,
        )?;
        design.design_face_source_groups =
            crate::design::decode::operands::face_sources::decode_face_source_groups(
                ctx,
                scan,
                &prereqs.design_types,
                &design.design_parameter_scopes,
                &prereqs.design_entity_headers,
            )?;
        design.design_canvas_images = crate::design::decode::canvas::decode_canvas_images(
            scan,
            &design.design_parameter_scopes,
        )?;
        design.design_decal_images = crate::design::decode::decal::decode_decal_images(
            scan,
            &design.design_parameter_scopes,
            &prereqs.design_types,
        )?;
        companions
    };
    design.design_parameter_companions = companions;
    drop(companion_headers);
    crate::design::decode::operands::fillets::disambiguate_fixed_fillet_parameters(
        &mut design.design_parameter_scopes,
        &prereqs.design_parameter_owners,
    );
    let mut existing = design
        .design_record_headers
        .iter()
        .filter_map(|record| {
            Some((
                cadmpeg_f3d_native::ids::native_stream(&record.id)?,
                record.record_index,
            ))
        })
        .collect::<std::collections::HashSet<_>>();
    let mut scope_headers = Vec::new();
    for scope in &design.design_parameter_scopes {
        let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&scope.id) else {
            continue;
        };
        if !existing.contains(&(stream, scope.record_index)) {
            existing.insert((stream, scope.record_index));
            let id = format!("{stream}:design-record-header#{}", scope.byte_offset());
            scope_headers.push(cadmpeg_f3d_native::records::decal::DesignRecordHeader {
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
                scope_headers.push(cadmpeg_f3d_native::records::decal::DesignRecordHeader {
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
    let mut profile_losses = Vec::new();
    if !unread_companions.is_empty() {
        profile_losses.push(
            crate::loss::F3dLossCode::ParameterCompanionUnread.note_records(
                &unread_companions,
                "parameter companion record(s) could not be read; their dimension data is absent.",
            ),
        );
    }
    for scope in design.design_parameter_scopes.iter_mut().filter(|scope| {
        scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::MoveFace
    }) {
        let Some(operation) = scope.move_operation() else {
            continue;
        };
        let transform_record_index = operation.transform_record_index;
        let start = usize::try_from(operation.form_offset)
            .ok()
            .and_then(|offset| offset.checked_sub(operation.relative_form_offset()?));
        let entry_name = cadmpeg_f3d_native::ids::native_stream(&scope.id)
            .and_then(|stream| {
                scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
                    .map(|entry| entry.name.as_str())
            })
            .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
        let record =
            crate::design::decode::record::DesignRecord::entity(entry_name, transform_record_index);
        let record = start.map_or(record, |offset| record.at(offset));
        let resolved = (|| -> Result<DesignRecordHeader, CodecError> {
            let invalid = || CodecError::malformed("MoveFace selected transform header is invalid");
            let start = start.ok_or_else(invalid)?;
            let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id).ok_or_else(invalid)?;
            let entry = scan
                .design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
                .ok_or_else(invalid)?;
            let bytes = scan.entry_bytes(&entry.name)?;
            let (tag, after_tag) = cadmpeg_f3d_native::bytes::lp_ascii_filtered_view(
                bytes,
                start,
                3..=3,
                u8::is_ascii_digit,
            )
            .ok_or_else(invalid)?;
            if cadmpeg_core::decode::View::u32_le_at(bytes, after_tag)
                != Some(transform_record_index)
            {
                return Err(invalid());
            }
            Ok(DesignRecordHeader {
                id: format!("{stream}:design-record-header#{start}"),
                record_index: transform_record_index,
                class_tag: tag.to_owned().try_into().map_err(|_| invalid())?,
                byte_offset: cadmpeg_core::decode::u64_from_index(start),
            })
        })();
        if let Some(selected) = crate::design::decode::record::recover(
            resolved,
            &mut profile_losses,
            cadmpeg_ir::unknown::part::Cause::Unreadable,
            record,
            format_args!("MoveFace transform record {transform_record_index} in {entry_name}"),
        )? {
            let selected_stream = cadmpeg_f3d_native::ids::native_stream(&selected.id);
            if let Some(header) = design.design_record_headers.iter_mut().find(|header| {
                cadmpeg_f3d_native::ids::native_stream(&header.id) == selected_stream
                    && header.record_index == selected.record_index
            }) {
                *header = selected;
            } else {
                design.design_record_headers.push(selected);
            }
        } else if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::MoveFace(
            slot,
        ) = scope.payload_mut()
        {
            *slot = None;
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
    let grouped_headers = crate::design::decode::operands::face_sources::indexed_operand_headers(
        &design.design_record_headers,
    );
    crate::design::decode::derived_base::mark_derived_base_owners(
        scan,
        &mut design.design_parameter_scopes,
    )?;
    crate::design::decode::derived_base::mark_derived_base_runs(
        scan,
        &mut design.design_parameter_scopes,
    )?;
    crate::design::decode::component_items::mark_component_items(
        scan,
        &mut design.design_parameter_scopes,
    )?;
    profile_losses.extend(
        crate::design::decode::body_consumers::mark_join_consumed_bodies(
            scan,
            &prereqs.design_body_bindings,
            &mut design.design_parameter_scopes,
        )?,
    );
    profile_losses.extend(
        crate::design::decode::operands::sketch_profiles::bind_sketch_profiles(
            scan,
            &mut design.design_parameter_scopes,
            &grouped_headers,
            &prereqs.design_entity_headers,
            &mut design.sketch_text_extrude_candidates,
        )?,
    );
    design.design_construction_operand_groups =
        crate::design::decode::operands::construction_groups::decode_construction_operand_groups(
            scan,
            &mut design.design_parameter_scopes,
            &grouped_headers,
            &prereqs.design_types,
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
        &mut profile_losses,
    )?;
    design.design_loft_legacy_body_carriers =
        crate::design::decode::operands::loft_carriers::decode_loft_legacy_body_carriers(
            scan,
            &design.design_parameter_scopes,
            &grouped_headers,
        )?;
    crate::design::decode::scopes::mirror::bind_mirror_constructions(
        ctx,
        scan,
        &mut design.design_parameter_scopes,
        &design.design_construction_operand_groups,
        (&grouped_headers, &prereqs.design_types),
        &prereqs.design_parameter_owners,
        &prereqs.construction_recipes,
    )?;
    crate::design::decode::scopes::mirror::bind_mirror_combine(
        scan,
        &mut design.design_parameter_scopes,
        &prereqs.design_types,
    )?;
    design.design_extrude_selection_groups =
        crate::design::decode::operands::extrude_selections::decode_extrude_selection_groups(
            scan,
            &design.design_parameter_scopes,
            &grouped_headers,
        )?;
    drop(grouped_headers);
    let indices = collect_related_indices(
        design
            .design_extrude_selection_groups
            .iter()
            .flat_map(|group| {
                let stream = cadmpeg_f3d_native::ids::native_stream(&group.id)
                    .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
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
                        let stream = cadmpeg_f3d_native::ids::native_stream(&group.id)
                            .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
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
    let construction_headers =
        crate::design::decode::operands::face_sources::indexed_operand_headers(
            &design.design_record_headers,
        );
    crate::design::decode::operands::construction_groups::bind_construction_operand_trailing_records(
        scan,
        &mut design.design_construction_operand_groups,
        &construction_headers,
        &mut profile_losses,
    )?;
    crate::design::decode::operands::construction_groups::bind_construction_operand_paths(
        scan,
        &mut design.design_construction_operand_groups,
        &construction_headers,
        &mut profile_losses,
    )?;
    let (identities, untyped_tracking_paths) =
        crate::design::decode::operands::construction_groups::decode_construction_operand_identities(
            scan,
            &design.design_construction_operand_groups,
            &construction_headers,
        )?;
    drop(construction_headers);
    design.design_construction_operand_identities = identities;
    let indices = collect_related_indices(
        crate::design::decode::operands::entity_selections::tracking_path_record_indices(
            &design.design_construction_operand_identities,
        ),
    );
    append_related_record_headers(scan, &mut design.design_record_headers, &indices)?;
    let identity_headers = crate::design::decode::operands::face_sources::indexed_operand_headers(
        &design.design_record_headers,
    );
    let scopes = design
        .design_parameter_scopes
        .iter()
        .filter_map(|scope| {
            Some((
                (
                    cadmpeg_f3d_native::ids::native_stream(&scope.id)?,
                    scope.record_index,
                ),
                scope,
            ))
        })
        .collect::<std::collections::HashMap<_, _>>();
    let identified_groups = design
        .design_construction_operand_identities
        .iter()
        .filter_map(|identity| {
            Some((
                cadmpeg_f3d_native::ids::native_stream(&identity.id)?,
                identity.group_record_index,
            ))
        })
        .collect::<std::collections::HashSet<_>>();
    design.design_edge_identity_operands =
        crate::design::decode::operands::edge_operands::decode_edge_identity_operands(
            scan,
            &design.design_parameter_scopes,
            &design.design_construction_operand_groups,
            &identity_headers,
            &mut profile_losses,
        )?;
    drop(identity_headers);
    let identity_member_groups = design
        .design_edge_identity_operands
        .iter()
        .filter_map(|operand| {
            Some((
                cadmpeg_f3d_native::ids::native_stream(&operand.id)?,
                operand.group_record_index,
            ))
        })
        .collect::<std::collections::HashSet<_>>();
    let decoded_groups = crate::design::decode::scopes::fillet_set::decoded_group_keys(
        &design.design_construction_operand_groups,
    );
    design.design_construction_operand_groups.retain(|group| {
        let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&group.id) else {
            return true;
        };
        let scope = scopes.get(&(stream, group.scope_record_index)).copied();
        crate::design::decode::operands::face_operand_frames::construction_operand_group_is_retained(
            scope,
            identified_groups.contains(&(stream, group.record_index))
                || identity_member_groups.contains(&(stream, group.record_index))
                || scope.is_some_and(|scope| scope.full_rounds().is_some()),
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
    let fillet_set_conflicts = crate::design::decode::scopes::fillet_set::settle_fillet_sets(
        &mut design.design_parameter_scopes,
        &decoded_groups,
        &mut design.design_fillet_radius_groups,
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
                let stream = cadmpeg_f3d_native::ids::native_stream(&identity.id)
                    .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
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
                        let stream = cadmpeg_f3d_native::ids::native_stream(&group.id)?;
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
    let operand_headers = crate::design::decode::operands::face_sources::indexed_operand_headers(
        &design.design_record_headers,
    );
    if cadmpeg_core::parallelism() > 1 {
        let scopes = &design.design_parameter_scopes;
        let extrude_groups = &design.design_extrude_selection_groups;
        let groups = &design.design_construction_operand_groups;
        let headers = &operand_headers;
        let header_slice = &design.design_record_headers;
        let recipes = &prereqs.construction_recipes;
        let (extrude_members, entity_operands, profile_selections, body_operands) =
            cadmpeg_f3d_native::scoped::scope(|scope| {
                let h_extrude = scope.spawn(move || {
                    crate::design::decode::operands::extrude_selections::decode_extrude_selection_members(
                        scan,
                        scopes,
                        extrude_groups,
                        headers,
                    )
                });
                let h_entity = scope.spawn(move || {
                    crate::design::decode::operands::entity_selections::decode_entity_selection_operands(
                        scan, scopes, groups, headers,
                    )
                });
                let h_body = scope.spawn(move || {
                    crate::design::decode::operands::body_recipes::decode_body_recipe_operands(
                        scan,
                        scopes,
                        groups,
                        header_slice,
                        recipes,
                    )
                });
                let profile_selections =
                    crate::design::decode::operands::sketch_profiles::decode_profile_curve_selections(
                        ctx, scan, groups, headers,
                    );
                (
                    h_extrude.join().unwrap_or_else(|_| {
                        Err(CodecError::malformed(
                            "extrude selection member decode failed",
                        ))
                    }),
                    h_entity.join().unwrap_or_else(|_| {
                        Err(CodecError::malformed(
                            "entity selection operand decode failed",
                        ))
                    }),
                    profile_selections,
                    h_body.join().unwrap_or_else(|_| {
                        Err(CodecError::malformed("body recipe operand decode failed"))
                    }),
                )
            });
        design.design_extrude_selection_members = extrude_members?;
        design.design_entity_selection_operands = entity_operands?;
        design.design_profile_curve_selections = profile_selections?;
        design.design_body_recipe_operands = body_operands?;
    } else {
        design.design_extrude_selection_members =
            crate::design::decode::operands::extrude_selections::decode_extrude_selection_members(
                scan,
                &design.design_parameter_scopes,
                &design.design_extrude_selection_groups,
                &operand_headers,
            )?;
        design.design_entity_selection_operands =
            crate::design::decode::operands::entity_selections::decode_entity_selection_operands(
                scan,
                &design.design_parameter_scopes,
                &design.design_construction_operand_groups,
                &operand_headers,
            )?;
        design.design_profile_curve_selections =
            crate::design::decode::operands::sketch_profiles::decode_profile_curve_selections(
                ctx,
                scan,
                &design.design_construction_operand_groups,
                &operand_headers,
            )?;
        design.design_body_recipe_operands =
            crate::design::decode::operands::body_recipes::decode_body_recipe_operands(
                scan,
                &design.design_parameter_scopes,
                &design.design_construction_operand_groups,
                &design.design_record_headers,
                &prereqs.construction_recipes,
            )?;
    }
    profile_losses.extend(
        crate::design::decode::operands::sketch_profiles::profile_entry_kind_losses(
            &design.design_profile_curve_selections,
        ),
    );
    crate::design::decode::operands::extrude_roles::restore_extrude_start_groups(
        &design.design_parameter_scopes,
        &mut design.design_construction_operand_groups,
        design
            .design_entity_selection_operands
            .iter()
            .map(|operand| {
                (
                    operand.id.as_str(),
                    operand.scope_record_index,
                    operand.group_record_index,
                )
            }),
    );
    crate::history::selection::bind_selection_history(
        &mut design.design_entity_selection_operands,
        &mut design.design_parameter_scopes,
        asm_histories,
    );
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
    if cadmpeg_core::parallelism() > 1 && asm_histories.len() > 1 {
        let histories = asm_histories;
        Schedule::at_once(cadmpeg_core::parallelism()).map(histories.len(), |index| {
            drop(histories[index].states_oldest_first());
        });
    }
    let (body_recipe_res, edge_res, owner_sources_res) = if cadmpeg_core::parallelism() > 1 {
        let scopes = &design.design_parameter_scopes;
        let recipes = &prereqs.construction_recipes;
        let histories = asm_histories;
        let construction_identities = &design.design_construction_operand_identities;
        let naming_spaces = &prereqs.design_component_naming_spaces;
        let body_bindings = &prereqs.design_body_bindings;
        let groups = &design.design_construction_operand_groups;
        let headers = &design.design_record_headers;
        let subentity_tags = geometry.persistent_subentity_tags;
        let body_operands = &mut design.design_body_recipe_operands;
        let extrude_members = &mut design.design_extrude_selection_members;
        let mut edge_losses = Vec::new();
        let (extrude_res, body_recipe_res, edge_res, owner_sources_res) =
            cadmpeg_f3d_native::scoped::scope(|scope| {
                let h_body = scope.spawn(move || {
                    crate::history::combine_tools::bind_body_operands(
                        body_operands,
                        recipes,
                        scopes,
                        crate::history::combine_tools::ComponentSources {
                            naming_spaces,
                            bindings: body_bindings,
                        },
                        histories,
                    )
                });
                let h_extrude = scope.spawn(move || {
                    crate::design::decode::operands::extrude_selections::bind_extrude_selection_identities(
                        extrude_members,
                        construction_identities,
                    );
                    crate::history::selection::bind_extrude_selection_history(
                        extrude_members,
                        naming_spaces,
                        body_bindings,
                        histories,
                    );
                });
                let h_owners = scope.spawn(move || {
                    crate::design::decode::operands::compact_owner::source_selectors(
                        scan,
                        groups,
                        construction_identities,
                        body_bindings,
                    )
                });
                let edge_res = (|| -> Result<_, CodecError> {
                    let mut operands =
                        crate::design::decode::operands::edge_operands::decode_edge_operands(
                            ctx,
                            scan,
                            scopes,
                            groups,
                            (headers, &operand_headers, &prereqs.design_types),
                            recipes,
                            &mut edge_losses,
                        )?;
                    crate::design::decode::operands::operand_candidates::bind_edge_operand_candidates(
                        &mut operands,
                        recipes,
                        subentity_tags,
                    );
                    Ok(operands)
                })();
                let extrude_res = h_extrude
                    .join()
                    .map_err(|_| CodecError::malformed("extrude selection history binding failed"));
                (
                    extrude_res,
                    h_body.join().map_err(|_| {
                        CodecError::malformed("body recipe operand history binding failed")
                    }),
                    edge_res,
                    h_owners.join().unwrap_or_else(|_| {
                        Err(CodecError::malformed(
                            "compact owner selector decode failed",
                        ))
                    }),
                )
            });
        profile_losses.extend(edge_losses);
        extrude_res?;
        (body_recipe_res, edge_res, owner_sources_res)
    } else {
        let body_recipe_losses = crate::history::combine_tools::bind_body_operands(
            &mut design.design_body_recipe_operands,
            &prereqs.construction_recipes,
            &design.design_parameter_scopes,
            crate::history::combine_tools::ComponentSources {
                naming_spaces: &prereqs.design_component_naming_spaces,
                bindings: &prereqs.design_body_bindings,
            },
            asm_histories,
        );
        crate::design::decode::operands::extrude_selections::bind_extrude_selection_identities(
            &mut design.design_extrude_selection_members,
            &design.design_construction_operand_identities,
        );
        crate::history::selection::bind_extrude_selection_history(
            &mut design.design_extrude_selection_members,
            &prereqs.design_component_naming_spaces,
            &prereqs.design_body_bindings,
            asm_histories,
        );
        let mut operands = crate::design::decode::operands::edge_operands::decode_edge_operands(
            ctx,
            scan,
            &design.design_parameter_scopes,
            &design.design_construction_operand_groups,
            (
                &design.design_record_headers,
                &operand_headers,
                &prereqs.design_types,
            ),
            &prereqs.construction_recipes,
            &mut profile_losses,
        )?;
        crate::design::decode::operands::operand_candidates::bind_edge_operand_candidates(
            &mut operands,
            &prereqs.construction_recipes,
            geometry.persistent_subentity_tags,
        );
        let owner_sources = crate::design::decode::operands::compact_owner::source_selectors(
            scan,
            &design.design_construction_operand_groups,
            &design.design_construction_operand_identities,
            &prereqs.design_body_bindings,
        )?;
        (Ok(body_recipe_losses), Ok(operands), Ok(owner_sources))
    };
    profile_losses.extend(body_recipe_res?.into_iter().map(|(_, loss)| loss));
    design.design_edge_operands = edge_res?;
    let mut scope_history_losses = Vec::new();
    let crate::history::scope_histories::ScopeHistories {
        bound: mut scope_histories,
        inferred: mut inferred_histories,
    } = crate::history::scope_histories::read_scope_histories(
        &design.design_parameter_scopes,
        &prereqs.design_body_bindings,
        &design.design_body_recipe_operands,
        crate::history::edge_recipe_scope::Sources {
            operands: &design.design_edge_operands,
            recipes: &prereqs.construction_recipes,
            tags: geometry.persistent_subentity_tags,
            primary_brep: geometry.primary_brep,
        },
        asm_histories,
        timelines,
        &mut scope_history_losses,
    );
    let owner_sources = owner_sources_res?;
    let lineage_scopes = crate::history::compact_lineage::bind(
        crate::history::compact_lineage::Inputs {
            scopes: &design.design_parameter_scopes,
            groups: &design.design_construction_operand_groups,
            identities: &design.design_construction_operand_identities,
            operands: &design.design_edge_identity_operands,
            recipes: &design.design_body_recipe_operands,
            owners: &owner_sources,
            histories: asm_histories,
            primary_brep: geometry.primary_brep,
        },
        &mut scope_histories,
    );
    inferred_histories.extend(lineage_scopes.iter().cloned());
    crate::history::selection::bind_circular_pattern_axes(
        &mut design.design_parameter_scopes,
        asm_histories,
        &scope_histories,
    );
    let (vertex_setup_res, face_setup_res, placement_setup_res) = cadmpeg_f3d_native::scoped::scope(
        |scope| {
            let scopes = &design.design_parameter_scopes;
            let groups = &design.design_construction_operand_groups;
            let headers = &operand_headers;
            let recipes = &prereqs.construction_recipes;
            let design_types = &prereqs.design_types;
            let entity_headers = &prereqs.design_entity_headers;
            let subentity_tags = geometry.persistent_subentity_tags;
            let h_vertex = scope.spawn(move || -> Result<_, CodecError> {
            let mut vertex_operands =
                crate::design::decode::operands::edge_operands::decode_edge_treatment_vertex_operands(
                    scan, scopes, groups, headers, recipes,
                )?;
            crate::design::decode::operands::edge_operands::bind_edge_treatment_vertex_candidates(
                &mut vertex_operands,
                subentity_tags,
            );
            Ok(vertex_operands)
        });
            let h_placements = scope.spawn(move || -> Result<_, CodecError> {
                let mut placement_losses = Vec::new();
                let mut placement_given_up = Vec::new();
                let placements = crate::design::decode::sketch::decode_sketch_placements(
                    scan,
                    scopes,
                    entity_headers,
                    &mut placement_losses,
                    &mut placement_given_up,
                )?;
                Ok((placements, placement_losses, placement_given_up))
            });
            let face_setup_res = (|| -> Result<_, CodecError> {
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
                crate::design::decode::operands::operand_candidates::bind_past_datum_faces(
                    &mut face_operands,
                    scopes,
                    &scope_histories,
                    recipes,
                    (subentity_tags, geometry.replaced_subentity_tags),
                );
                Ok((face_operands, face_operand_losses))
            })();
            let vertex_setup_res = h_vertex.join().unwrap_or_else(|_| {
                Err(CodecError::malformed(
                    "edge treatment vertex operand decode failed",
                ))
            });
            let placement_setup_res = h_placements
                .join()
                .unwrap_or_else(|_| Err(CodecError::malformed("sketch placement decode failed")));
            (vertex_setup_res, face_setup_res, placement_setup_res)
        },
    );
    let mut vertex_operands = vertex_setup_res?;
    let (mut face_operands, face_operand_losses) = face_setup_res?;
    let (sketch_placements, placement_losses, placement_given_up) = placement_setup_res?;
    design.design_sketch_placements = sketch_placements;
    crate::design::decode::operands::extrude_roles::restore_extrude_start_groups(
        &design.design_parameter_scopes,
        &mut design.design_construction_operand_groups,
        face_operands.iter().filter_map(|operand| {
            Some((
                operand.id.as_str(),
                operand.scope_record_index,
                operand.group_record_index()?,
            ))
        }),
    );
    let swept = crate::history::binding_histories::bind_related_history_sweep(
        ctx,
        crate::history::binding_histories::RelatedHistoryInputs {
            edge_identities: &mut design.design_edge_identity_operands,
            edge_operands: &mut design.design_edge_operands,
            vertex_operands: &mut vertex_operands,
            face_operands: &mut face_operands,
            scopes: &design.design_parameter_scopes,
            operand_groups: &design.design_construction_operand_groups,
            recipes: &prereqs.construction_recipes,
            histories: asm_histories,
            scope_histories: &scope_histories,
            lineage_scopes: &lineage_scopes,
        },
    );
    let (face_boundaries, edge_selection_notes) = swept.edge_operands?;
    design.asm_face_boundaries = face_boundaries;
    swept.vertex_operands?;
    design.design_edge_treatment_vertex_operands = vertex_operands;
    let face_history_losses = swept.face_losses?;
    crate::history::datum_faces::bind_datum_face_history(
        &mut face_operands,
        &design.design_parameter_scopes,
        timelines,
        &prereqs.construction_recipes,
        asm_histories,
        &scope_histories,
        geometry.faces.iter().any(|face| {
            crate::history::brep_source::entity_brep_source(face.id.as_str()).is_some()
        }),
    )?;
    design.design_face_operands = face_operands;
    profile_losses.extend(face_operand_losses);
    profile_losses.extend(face_history_losses.losses);
    profile_losses.extend(
        crate::design::decode::operands::work_constructions::bind_work_plane_constructions(
            scan,
            &mut design.design_parameter_scopes,
            &operand_headers,
            &prereqs.construction_recipes,
            &prereqs.design_parameter_owners,
            &prereqs.design_parameters,
            &design.design_placement_constructions,
        )?,
    );
    crate::design::decode::operands::work_constructions::bind_work_point_input_carriers(
        scan,
        &mut design.design_parameter_scopes,
        crate::design::decode::operands::work_constructions::WorkPointCarrierInputs {
            headers: &operand_headers,
            recipes: &prereqs.construction_recipes,
            edge_operands: &design.design_edge_operands,
            sketch_points,
            types: &prereqs.design_types,
        },
        &mut profile_losses,
    )?;
    crate::design::decode::operands::edge_operands::bind_vertex_recipe_candidates(
        &mut design.design_parameter_scopes,
        geometry.persistent_subentity_tags,
    );
    let datum_picks = crate::design::decode::operands::datum_inputs::read(
        ctx,
        scan,
        &design.design_parameter_scopes,
        crate::design::decode::operands::datum_inputs::DatumInputRecords {
            headers: &design.design_record_headers,
            groups: &design.design_construction_operand_groups,
            recipes: &prereqs.construction_recipes,
            sketch_points,
            types: &prereqs.design_types,
            decals: &design.design_decal_images,
            bodies: &design.design_body_recipe_operands,
        },
    )?;
    let foot_origins =
        crate::design::decode::placement_construction::work_planes::foot_origin_placements(
            &design.design_sketch_placements,
            &design.design_parameter_scopes,
            &design.design_placement_constructions,
        );
    let model = crate::design::decode::body::design_model_selection(scan)?;
    let post_swept = crate::history::binding_histories::bind_post_related_history_sweep(
        ctx,
        crate::history::binding_histories::PostRelatedHistoryInputs {
            scan,
            scopes: &mut design.design_parameter_scopes,
            groups: &mut design.design_construction_operand_groups,
            entity_operands: &design.design_entity_selection_operands,
            face_operands: &design.design_face_operands,
            identities: &design.design_construction_operand_identities,
            datum_picks,
            sketch_derivations: &mut design.sketch_derivations,
            sketch_points,
            sketch_curves: sketch_curve_identities,
            sketch_placements: &design.design_sketch_placements,
            foot_origins: &foot_origins,
            linear_tolerance: geometry.tolerances.linear.get(),
            naming_spaces: &prereqs.design_component_naming_spaces,
            timelines,
            headers: &operand_headers,
            recipes: &prereqs.construction_recipes,
            design_types: &prereqs.design_types,
            histories: asm_histories,
            scope_histories: &scope_histories,
            model_blobs: &model.blob_names,
        },
    )?;
    let shell_wall_selections = post_swept.shell_wall_selections;
    profile_losses.extend(post_swept.vertex_losses?);
    profile_losses.extend(post_swept.mirror_losses);
    post_swept.datum_inputs?;
    profile_losses.extend(
        crate::history::selection::bind_edge_identity_bounded_face_rules(
            &mut design.design_edge_identity_operands,
            &design.design_face_operands,
        ),
    );
    profile_losses.extend(placement_losses);
    post_swept.sketch_derivations?;
    let given_up = crate::design::decode::record::give_up_frames(ctx, scan, placement_given_up)?;
    let mut stream_lengths = cadmpeg_f3d_native::history_records::fast_map::FastMap::default();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let bytes = scan.entry_bytes(&entry.name)?;
        let stream = cadmpeg_f3d_native::ids::native_scope(&entry.name);
        stream_lengths.insert(stream, bytes.len());
    }
    let companion_inputs = crate::design::decode::parameters::ParameterCompanionInputs {
        parameters: &prereqs.design_parameters,
        owners: &prereqs.design_parameter_owners,
        scopes: &design.design_parameter_scopes,
        entities: &prereqs.design_entity_headers,
        headers: &design.design_record_headers,
        recipes: &prereqs.construction_recipes,
        stream_lengths: &stream_lengths,
    };
    design.design_parameter_companions =
        crate::design::decode::parameters::bind_parameter_companion_payloads(
            std::mem::take(&mut design.design_parameter_companions),
            &companion_inputs,
        );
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
        own_names: face_history_losses.own_names,
        given_up,
        scope_histories,
        inferred_histories,
        scope_history_losses,
        shell_wall_selections,
    })
}
