// SPDX-License-Identifier: Apache-2.0
//! Autodesk Fusion native design and construction-history records.

#![deny(clippy::disallowed_methods)]
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::parallelism;

mod arenas;
mod history;

thread_local! {
    static LOAD_HOOK: std::cell::Cell<Option<fn()>> = const { std::cell::Cell::new(None) };
}

pub fn set_load_hook(hook: Option<fn()>) -> Option<fn()> {
    LOAD_HOOK.replace(hook)
}

use serde::{Deserialize, Serialize};

use crate::history_records::AsmHistory;
use crate::records::{
    act::{ActComponentLink, ActEntity, ActGuid, ActRegistryChannel, ActTableReference},
    bodies::{BodyVisibility, DesignBodyBinding, DesignBodyBounds, DesignBodyMember},
    cam::{ManufacturingOperation, ManufacturingSetup, ManufacturingTool},
    canvas::DesignCanvasImage,
    configuration::DesignConfiguration,
    decal::{DesignDecalImage, DesignRecordHeader},
    design_intent::DesignIntentFailure,
    dimension_locus_arenas::{DesignDimensionLocusPairs, DesignDimensionNullLocusPairs},
    dimensions::{
        DesignDimensionAnnotationFrame, DesignDimensionLocusGroup,
        DesignDimensionPresentationFrame, DesignDimensionRecipeRecord,
    },
    entity_header::{DesignEntityHeader, DesignFeatureTimeline, SegmentType},
    feature::{
        assembly_features::DesignComponentOccurrence, derived_context::DesignDerivedContext,
        new_component::DesignNewComponent, scope::DesignParameterScope,
        surface_ops::DesignSurfaceTrimOperation, timeline_group::DesignTimelineGroup,
        work_geometry::DesignEdgeTreatmentVertexOperand,
    },
    inline_mesh::DesignInlineMesh,
    mesh::DesignMeshFeature,
    parameters::{DesignParameter, DesignParameterCompanion, DesignParameterOwner},
    placement_construction::DesignPlacementConstruction,
    recipes::{ConstructionRecipe, CreationTimestamp, DesignComponentNamingSpace},
    references::{DesignMaterialAssignment, LostEdgeReference, PersistentReference},
    sketch_geometry::{
        SketchCurveIdentity, SketchDerivation, SketchGeometryGroup, SketchPoint, SketchSurface,
        SketchText,
    },
    sketch_links::{PersistentDesignLink, PersistentSubentityTag, SketchCurveLink},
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
    },
    xref::{DerivedReference, XrefDesign, XrefReference},
};
pub use arenas::F3D_ARENA_NAMES;
pub use history::HISTORY_CHILD_ARENAS;

use arenas::{ArenaTable, Read, ARENAS};
use cadmpeg_asm::brep::records::{
    BodyNativeKey, EdgeContinuity, EdgeOwnership, FaceNativeKey, FaceSidedness,
    MeshSurfaceSentinel, TolerantCoedgeParameters, TolerantEdgeTail, TolerantVertexTail,
    TransformHints, VertexOwnership, WireTopology,
};

/// Autodesk Fusion records retained outside the format-neutral model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct F3dNative {
    #[serde(default)]
    pub cam_setups: Vec<ManufacturingSetup>,
    #[serde(default)]
    pub cam_operations: Vec<ManufacturingOperation>,
    #[serde(default)]
    pub cam_tools: Vec<ManufacturingTool>,
    #[serde(default)]
    pub cam_parameters: Vec<serde_json::Value>,
    #[serde(default)]
    pub cam_tool_definitions: Vec<serde_json::Value>,
    #[serde(default)]
    pub cam_operation_definitions: Vec<serde_json::Value>,
    #[serde(default)]
    pub cam_setup_definitions: Vec<serde_json::Value>,
    #[serde(default)]
    pub cam_tool_documents: Vec<crate::records::cam::CamToolDocument>,
    /// Fusion ACT change-tracking table entities.
    #[serde(default)]
    pub act_entities: Vec<ActEntity>,
    /// Fusion ACT stream-wide asset/change-version GUID pool.
    #[serde(default)]
    pub act_guids: Vec<ActGuid>,
    /// Fusion ACT stream-wide named channel registry.
    #[serde(default)]
    pub act_registry_channels: Vec<ActRegistryChannel>,
    /// Fusion ACT component-to-registry links.
    #[serde(default)]
    pub act_component_links: Vec<ActComponentLink>,
    /// Fusion ACT table references between the GUID pool and channel registry.
    #[serde(default)]
    pub act_table_references: Vec<ActTableReference>,
    /// Native Design-join keys stored on ASM bodies.
    #[serde(default)]
    pub body_native_keys: Vec<BodyNativeKey>,
    /// Design browser-node visibility joined to solved ASM bodies.
    #[serde(default)]
    pub body_visibilities: Vec<BodyVisibility>,
    /// Design `MetaStream` type-table entries.
    #[serde(default)]
    pub design_types: Vec<SegmentType>,
    /// Whole-body operands joined to persistent body construction recipes.
    #[serde(default)]
    pub design_body_recipe_operands: Vec<DesignBodyRecipeOperand>,
    /// Independent reference runs after whole-body operand UUIDs.
    #[serde(default)]
    pub design_body_reference_tails:
        Vec<crate::records::body_reference_tail::DesignBodyReferenceTail>,
    /// Exact role-less body carriers paired with legacy Boolean-Loft groups.
    #[serde(default)]
    pub design_loft_legacy_body_carriers: Vec<DesignLoftLegacyBodyCarrier>,
    /// Exact image-plane bindings owned by Canvas timeline objects.
    #[serde(default)]
    pub design_canvas_images: Vec<DesignCanvasImage>,
    /// Exact image and target bindings owned by Decal timeline objects.
    #[serde(default)]
    pub design_decal_images: Vec<DesignDecalImage>,
    /// Complete typed `Base Mesh Feature` Design graphs.
    #[serde(default)]
    pub design_mesh_features: Vec<DesignMeshFeature>,
    /// Triangle meshes that `Mesh` scopes store in their Design streams.
    #[serde(default)]
    pub design_inline_meshes: Vec<DesignInlineMesh>,
    /// Exact local component-definition and placed-occurrence carriers.
    #[serde(default)]
    pub design_component_occurrences: Vec<DesignComponentOccurrence>,
    /// Component-path carriers whose elements are all local records.
    #[serde(default)]
    pub design_component_paths: Vec<crate::records::component_path::DesignComponentPath>,
    /// Component-local entity naming spaces selected by context UUID.
    #[serde(default)]
    pub design_component_naming_spaces: Vec<DesignComponentNamingSpace>,
    /// Annotated paired dimension frames governing parameter companions.
    #[serde(default)]
    pub design_dimension_annotation_frames: Vec<DesignDimensionAnnotationFrame>,
    /// Fusion presentation frames governing parameter companions.
    #[serde(default)]
    pub design_dimension_presentation_frames: Vec<DesignDimensionPresentationFrame>,
    /// Typed paired loci recovered from dimensional companion graphs.
    #[serde(default)]
    pub design_dimension_locus_pairs: DesignDimensionLocusPairs,
    /// Counted typed loci recovered from dimensional companion graphs.
    #[serde(default)]
    pub design_dimension_locus_groups: Vec<DesignDimensionLocusGroup>,
    /// Null-plus-typed loci recovered from dimensional companion graphs.
    #[serde(default)]
    pub design_dimension_null_locus_pairs: DesignDimensionNullLocusPairs,
    /// Indexed records containing dimension-owned construction recipes.
    #[serde(default)]
    pub design_dimension_recipe_records: Vec<DesignDimensionRecipeRecord>,
    /// Edge-selection operands recovered from Fillet and Chamfer scopes.
    #[serde(default)]
    pub design_edge_operands: Vec<DesignEdgeOperand>,
    /// Corner-vertex operands recovered from edge-treatment groups.
    #[serde(default)]
    pub design_edge_treatment_vertex_operands: Vec<DesignEdgeTreatmentVertexOperand>,
    /// Persistent selection identities recovered from Fillet and Chamfer groups.
    #[serde(default)]
    pub design_edge_identity_operands: Vec<DesignEdgeIdentityOperand>,
    /// Face-selection operands recovered from Extrude construction groups.
    #[serde(default)]
    pub design_face_operands: Vec<DesignFaceOperand>,
    /// Ordered persistent source identities recovered from Face operations.
    #[serde(default)]
    pub design_face_source_groups: Vec<DesignFaceSourceGroup>,
    /// Counted Design scope lists in authored feature order.
    #[serde(default)]
    pub design_feature_timelines: Vec<DesignFeatureTimeline>,
    /// New-component groups joined to their occurrence steps.
    #[serde(default)]
    pub design_new_components: Vec<DesignNewComponent>,
    #[serde(default)]
    pub design_derived_contexts: Vec<DesignDerivedContext>,
    /// Timeline groups with their member items.
    #[serde(default)]
    pub design_timeline_groups: Vec<DesignTimelineGroup>,
    /// Counted construction-operand groups owned by feature parameter scopes.
    #[serde(default)]
    pub design_construction_operand_groups: Vec<DesignConstructionOperandGroup>,
    /// Persistent identity frames named by construction-operand groups.
    #[serde(default)]
    pub design_construction_operand_identities: Vec<DesignConstructionOperandIdentity>,
    /// Counted selection groups owned by Extrude parameter scopes.
    #[serde(default)]
    pub design_extrude_selection_groups: Vec<DesignExtrudeSelectionGroup>,
    /// Fixed-width members named by Extrude selection groups.
    #[serde(default)]
    pub design_extrude_selection_members: Vec<DesignExtrudeSelectionMember>,
    /// Nested persistent-entity operands named by counted construction groups.
    #[serde(default)]
    pub design_entity_selection_operands: Vec<DesignEntitySelectionOperand>,
    /// Radius parameters paired with counted Fillet edge groups.
    #[serde(default)]
    pub design_fillet_radius_groups: Vec<DesignFilletRadiusGroup>,
    /// Contained design-intent decode failures. A document with one holds
    /// none of the records design-intent decoding produces.
    #[serde(default)]
    pub design_intent_failures: Vec<DesignIntentFailure>,
    /// Typed-reference profile selections that list Sketch curve loops.
    #[serde(default)]
    pub design_profile_curve_selections:
        Vec<crate::records::topology::entity_selection::DesignProfileCurveSelection>,
    /// Fixed prefixes of indexed records paired with parameter owners.
    #[serde(default)]
    pub design_parameter_companions: Vec<DesignParameterCompanion>,
    /// Same-index-delimited owner frames for indexed Design parameters.
    #[serde(default)]
    pub design_parameter_owners: Vec<DesignParameterOwner>,
    /// Sketch and construction-operation records that scope parameters.
    #[serde(default)]
    pub design_parameter_scopes: Vec<DesignParameterScope>,
    /// Freedoms and limits of assembly joints with relative motion.
    #[serde(default)]
    pub design_joint_motions: Vec<crate::records::feature::joint_motion::DesignJointMotion>,
    /// Hidden-occurrence records resolved against the occurrence carriers of
    /// their stream.
    #[serde(default)]
    pub design_hidden_occurrences: Vec<crate::records::hidden_occurrences::DesignHiddenOccurrence>,
    /// MetaStream-bounded common sheet-metal settings frames.
    #[serde(default)]
    pub design_sheet_metal_settings:
        Vec<crate::records::sheet_metal_settings::DesignSheetMetalSettings>,
    /// Exact BRep-cell carriers owned by `SurfaceTrim` operations.
    #[serde(default)]
    pub design_surface_trim_operations: Vec<DesignSurfaceTrimOperation>,
    /// Indexed Design parameter and expression records.
    #[serde(default)]
    pub design_parameters: Vec<DesignParameter>,
    /// Local-to-model placement frames for Design sketches.
    #[serde(default)]
    pub design_sketch_placements: Vec<DesignSketchPlacement>,
    /// Versioned placement members and their exact reference encodings.
    #[serde(default)]
    pub design_placement_constructions: Vec<DesignPlacementConstruction>,
    /// Self-validating per-entity headers from the Design `BulkStream`.
    #[serde(default)]
    pub design_entity_headers: Vec<DesignEntityHeader>,
    /// Indexed dynamic-class record headers from the Design `BulkStream`.
    #[serde(default)]
    pub design_record_headers: Vec<DesignRecordHeader>,
    /// `BodiesRoot` list members from the Design `BulkStream`.
    #[serde(default)]
    pub design_body_members: Vec<DesignBodyMember>,
    /// Ordered BREP body-map pairs from Design streams.
    #[serde(default)]
    pub design_body_bindings: Vec<DesignBodyBinding>,
    /// Triplicated axis-aligned bounds cached by Design body containers.
    #[serde(default)]
    pub design_body_bounds: Vec<DesignBodyBounds>,
    /// Design configuration tables and rules with complete JSON payloads.
    #[serde(default)]
    pub design_configurations: Vec<DesignConfiguration>,
    /// Design entity-to-material assignment records.
    #[serde(default)]
    pub design_material_assignments: Vec<DesignMaterialAssignment>,
    /// Kernel continuity classifications stored on solved ASM edges.
    #[serde(default)]
    pub edge_continuities: Vec<EdgeContinuity>,
    /// Native owner-coedge selectors stored on ASM edges.
    #[serde(default)]
    pub edge_ownerships: Vec<EdgeOwnership>,
    /// Native single/double-sided classifications stored on ASM faces.
    #[serde(default)]
    pub face_sidedness: Vec<FaceSidedness>,
    /// Native Design-join keys stored on solved ASM faces.
    #[serde(default)]
    pub face_native_keys: Vec<FaceNativeKey>,
    /// Parametric regeneration recipes from the Design `BulkStream`.
    #[serde(default)]
    pub construction_recipes: Vec<ConstructionRecipe>,
    /// Original authoring times attached to solved entities.
    #[serde(default)]
    pub creation_timestamps: Vec<CreationTimestamp>,
    /// Persistent Fusion design identifiers attached to solved B-rep entities.
    #[serde(default)]
    pub persistent_design_links: Vec<PersistentDesignLink>,
    /// Persistent point/curve references from Design construction records.
    #[serde(default)]
    pub persistent_references: Vec<PersistentReference>,
    /// Variable-width persistent tag groups attached to solved faces and edges.
    #[serde(default)]
    pub persistent_subentity_tags: Vec<PersistentSubentityTag>,
    /// Provenance links from sketch curves to generated B-rep coedges.
    #[serde(default)]
    pub sketch_curve_links: Vec<SketchCurveLink>,
    /// Bidirectional relations owned by sketch containers.
    #[serde(default)]
    pub sketch_relations: Vec<SketchRelation>,
    /// Persistent source sketch points.
    #[serde(default)]
    pub sketch_points: Vec<SketchPoint>,
    /// Persistent identity pairs attached to source sketch-curve records.
    #[serde(default)]
    pub sketch_curve_identities: Vec<SketchCurveIdentity>,
    /// Persistent tensor-product surfaces owned by spatial sketches.
    #[serde(default)]
    pub sketch_surfaces: Vec<SketchSurface>,
    #[serde(default)]
    pub sketch_geometry_groups: Vec<SketchGeometryGroup>,
    /// The projections, inclusions and intersections of model geometry
    /// into sketches.
    #[serde(default)]
    pub sketch_derivations: Vec<SketchDerivation>,
    /// Persistent text entities owned by planar sketches.
    #[serde(default)]
    pub sketch_texts: Vec<SketchText>,
    /// Construction-history edge selections that Fusion could not re-resolve.
    #[serde(default)]
    pub lost_edge_references: Vec<LostEdgeReference>,
    /// Zero-payload ASM mesh-surface sentinels linked to unknown exact surfaces.
    #[serde(default)]
    pub mesh_surface_sentinels: Vec<MeshSurfaceSentinel>,
    /// Native owner-edge and endpoint-slot fields stored on ASM vertices.
    #[serde(default)]
    pub vertex_ownerships: Vec<VertexOwnership>,
    /// Native parameter intervals stored on tolerant ASM coedges.
    #[serde(default)]
    pub tolerant_coedge_parameters: Vec<TolerantCoedgeParameters>,
    /// Native trailing LONG slots stored on tolerant ASM edges.
    #[serde(default)]
    pub tolerant_edge_tails: Vec<TolerantEdgeTail>,
    /// Native trailing f32 slots stored on tolerant ASM vertices.
    #[serde(default)]
    pub tolerant_vertex_tails: Vec<TolerantVertexTail>,
    /// Native transform rotation/reflection/shear classifications.
    #[serde(default)]
    pub transform_hints: Vec<TransformHints>,
    /// Native wire records and their side classifications.
    #[serde(default)]
    pub wire_topologies: Vec<WireTopology>,
    /// Container external-reference design entries
    /// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
    #[serde(default)]
    pub xref_designs: Vec<XrefDesign>,
    #[serde(default)]
    pub derived_references: Vec<DerivedReference>,
    #[serde(default)]
    pub display_poses: Vec<crate::records::scene::DisplayPose>,
    /// Container outgoing XREF placements
    /// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
    #[serde(default)]
    pub xref_references: Vec<XrefReference>,
    /// ASM construction-history containers and their linked delta states.
    #[serde(default)]
    pub asm_histories: Vec<AsmHistory>,
    /// Historical face boundaries named by edge-recipe reference contexts.
    #[serde(default)]
    pub asm_face_boundaries: Vec<crate::records::topology::historical_context::AsmFaceBoundary>,
}

impl F3dNative {
    pub fn order_records(&self) -> crate::records::feature::derived_base::OrderRecords<'_> {
        crate::records::feature::derived_base::OrderRecords {
            timelines: &self.design_feature_timelines,
            bodies: &self.design_body_bindings,
        }
    }

    fn entity_record_header_count(&self) -> usize {
        let mut parameter_records = std::collections::HashSet::new();
        let mut note = |id: &str, record_index: u32| {
            if let Some(stream) = crate::ids::native_stream(id) {
                parameter_records.insert((stream.to_owned(), record_index));
            }
        };
        for scope in &self.design_parameter_scopes {
            note(&scope.id, scope.record_index);
        }
        for parameter in &self.design_parameters {
            note(&parameter.id, parameter.record_index);
        }
        for owner in &self.design_parameter_owners {
            note(owner.id(), owner.record_index());
        }
        for companion in &self.design_parameter_companions {
            note(companion.id(), companion.record_index());
        }
        self.design_record_headers
            .iter()
            .filter(|header| {
                crate::ids::native_stream(&header.id).is_none_or(|stream| {
                    !parameter_records.contains(&(stream.to_owned(), header.record_index))
                })
            })
            .count()
    }

    pub fn geometry_record_count(&self) -> usize {
        [
            self.design_feature_timelines
                .iter()
                .map(|timeline| timeline.frame().items().len())
                .sum::<usize>(),
            self.entity_record_header_count(),
            self.design_sketch_placements.len(),
            self.design_placement_constructions.len(),
            self.sketch_points.len(),
            self.sketch_curve_identities.len(),
            self.sketch_surfaces.len(),
            self.sketch_geometry_groups.len(),
            self.sketch_derivations.len(),
            self.sketch_texts.len(),
            self.sketch_relations.len(),
            self.design_component_occurrences.len(),
            self.design_component_paths.len(),
            self.design_mesh_features.len(),
            self.design_inline_meshes.len(),
            self.design_joint_motions.len(),
            self.design_surface_trim_operations.len(),
            self.design_sheet_metal_settings.len(),
            self.construction_recipes.len(),
            self.persistent_references.len(),
            self.design_body_bounds.len(),
            self.design_body_recipe_operands.len(),
            self.design_loft_legacy_body_carriers.len(),
            self.design_edge_operands.len(),
            self.design_edge_treatment_vertex_operands.len(),
            self.design_edge_identity_operands.len(),
            self.design_face_operands.len(),
            self.design_face_source_groups.len(),
            self.design_profile_curve_selections.len(),
            self.design_construction_operand_groups.len(),
            self.design_construction_operand_identities.len(),
            self.design_extrude_selection_groups.len(),
            self.design_extrude_selection_members.len(),
            self.design_entity_selection_operands.len(),
            self.design_fillet_radius_groups.len(),
            self.design_dimension_annotation_frames.len(),
            self.design_dimension_presentation_frames.len(),
            self.design_dimension_locus_pairs.len(),
            self.design_dimension_locus_groups.len(),
            self.design_dimension_null_locus_pairs.len(),
            self.design_dimension_recipe_records.len(),
        ]
        .into_iter()
        .sum()
    }

    pub fn load_inner(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
    ) -> Result<Self, cadmpeg_ir::NativeConvertError> {
        Self::load_impl(
            ctx,
            namespace,
            None,
            Self::is_namespace_compacted(namespace),
            false,
        )
    }

    pub fn load_with_options(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
        skip_pipe_admit: bool,
    ) -> Result<Self, cadmpeg_ir::NativeConvertError> {
        Self::load_impl(ctx, namespace, None, skip_pipe_admit, false)
    }

    pub fn load_for_compacted_validation(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
    ) -> Result<Self, cadmpeg_ir::NativeConvertError> {
        Self::load_impl(ctx, namespace, None, true, true)
    }

    pub fn load_fragment(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
    ) -> Result<(Self, Vec<String>), cadmpeg_ir::NativeConvertError> {
        let mut skipped = Vec::new();
        let native = Self::load_impl(
            ctx,
            namespace,
            Some(&mut skipped),
            Self::is_namespace_compacted(namespace),
            false,
        )?;
        Ok((native, skipped))
    }

    fn load_impl(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
        mut skipped: Option<&mut Vec<String>>,
        skip_pipe_admit: bool,
        compacted_only: bool,
    ) -> Result<Self, cadmpeg_ir::NativeConvertError> {
        let mut native =
            Self::load_non_history_arenas(ctx, namespace, skipped.as_deref_mut(), compacted_only)?;
        history::read_states(
            ctx,
            namespace,
            &mut native.asm_histories,
            skipped.as_deref_mut(),
        )?;
        if !skip_pipe_admit {
            if let Err(error) = crate::records::feature::path_features::pipe::admit_scopes(
                &native.design_parameter_scopes,
                &native.design_types,
                &native.design_record_headers,
                &native.design_parameter_owners,
                &native.design_construction_operand_groups,
            ) {
                match skipped {
                    Some(skipped) => skipped.push(format!("pipe stream admission: {error}")),
                    None => return Err(error),
                }
            }
        }
        Ok(native)
    }

    fn load_non_history_arenas(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
        mut skipped: Option<&mut Vec<String>>,
        compacted_only: bool,
    ) -> Result<Self, cadmpeg_ir::NativeConvertError> {
        if let Some(hook) = LOAD_HOOK.get() {
            hook();
        }
        let readers: Vec<Read> = ARENAS
            .iter()
            .filter(|arena| !compacted_only || Self::is_compacted_validation_arena(arena.name))
            .filter_map(|arena| arena.read)
            .collect();
        let on_forks = if skipped.is_none() {
            ctx.fork_prefix(parallelism(), &readers, |ctx, read| {
                read(ctx, namespace, None).ok()
            })
        } else {
            Vec::new()
        };
        let mut native = Self::default();
        let rest = &readers[on_forks.len()..];
        for set in on_forks {
            set(&mut native);
        }
        for read in rest {
            read(ctx, namespace, skipped.as_deref_mut())?(&mut native);
        }
        native
            .design_types
            .sort_by(|a, b| a.table_position().cmp(&b.table_position()));
        Ok(native)
    }

    pub fn store_history_children(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        namespace: &mut cadmpeg_ir::NativeNamespace,
    ) -> Result<(), cadmpeg_ir::NativeConvertError> {
        self.store_decoded_with_filter(ctx, namespace, |name| HISTORY_CHILD_ARENAS.contains(&name))
    }

    pub fn store_projection_inputs(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        namespace: &mut cadmpeg_ir::NativeNamespace,
        archive: bool,
        assembly: bool,
        reads_arena: impl Fn(&str) -> bool,
    ) -> Result<(), cadmpeg_ir::NativeConvertError> {
        use cadmpeg_core::decode::Product;
        let needed = |arena: &str| match arena {
            "xref_designs"
            | "xref_references"
            | "design_component_occurrences"
            | "design_component_naming_spaces" => true,
            "design_types" => archive || assembly,
            "design_decal_images" => true,
            "design_parameter_scopes" => archive || assembly || ctx.wants(Product::ModelingHistory),
            "design_configurations" | "design_parameters" => {
                ctx.depth() == cadmpeg_core::decode::DecodeDepth::Design
            }
            "design_feature_timelines"
            | "design_new_components"
            | "design_timeline_groups"
            | "design_parameter_owners"
            | "design_joint_motions"
            | "design_body_bindings"
            | "body_visibilities" => {
                ctx.wants(Product::ModelingHistory)
                    || (archive && ctx.depth() == cadmpeg_core::decode::DecodeDepth::Design)
            }
            _ => ctx.wants(Product::ModelingHistory) && reads_arena(arena),
        };
        self.store_decoded_with_filter(ctx, namespace, needed)
    }

    /// Stores the arenas that `keep` names, the delta states without their
    /// transitions.
    pub fn store_decoded_with_filter(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        namespace: &mut cadmpeg_ir::NativeNamespace,
        keep: impl Fn(&str) -> bool,
    ) -> Result<(), cadmpeg_ir::NativeConvertError> {
        for arena in ARENAS.iter().filter(|arena| keep(arena.name)) {
            if arena.name == history::DELTA_STATES {
                history::store_delta_state_headers(self, ctx, namespace, arena.name)?;
            } else {
                (arena.store)(self, ctx, namespace, arena.name)?;
            }
        }
        Ok(())
    }

    pub fn store(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        namespace: &mut cadmpeg_ir::NativeNamespace,
    ) -> Result<(), cadmpeg_ir::NativeConvertError> {
        for arena in ARENAS {
            (arena.store)(self, ctx, namespace, arena.name)?;
        }
        Ok(())
    }
}

/// Reads the arena `name`, whose records `field` holds.
fn load_table<T: ArenaTable>(
    ctx: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::NativeNamespace,
    name: &str,
    _field: fn(&F3dNative) -> &T,
) -> Result<Vec<T::Stored>, cadmpeg_ir::NativeConvertError> {
    namespace.arena_as_for_decode(ctx, name)
}

macro_rules! arena_loaders {
    ($($fn_name:ident => $arena:ident: $record:ty;)+) => {
        $(
            pub fn $fn_name(
                ctx: &DecodeContext<'_>,
                namespace: &cadmpeg_ir::NativeNamespace,
            ) -> Result<Vec<$record>, cadmpeg_ir::NativeConvertError> {
                load_table(ctx, namespace, stringify!($arena), |native| &native.$arena)
            }
        )+
    };
}

/// Reads the records of the arena `name`, which `field` holds, one by one.
fn iter_table<'a, T: ArenaTable + 'a>(
    ctx: &'a DecodeContext<'_>,
    namespace: &'a cadmpeg_ir::NativeNamespace,
    name: &'a str,
    _field: fn(&F3dNative) -> &T,
) -> impl Iterator<Item = Result<T::Stored, cadmpeg_ir::NativeConvertError>> + 'a {
    namespace.arena_iter_as_for_decode(ctx, name)
}

macro_rules! arena_iters {
    ($($fn_name:ident => $arena:ident: $record:ty;)+) => {
        $(
            pub fn $fn_name<'a>(
                ctx: &'a DecodeContext<'_>,
                namespace: &'a cadmpeg_ir::NativeNamespace,
            ) -> impl Iterator<Item = Result<$record, cadmpeg_ir::NativeConvertError>> + 'a {
                iter_table(ctx, namespace, stringify!($arena), |native| &native.$arena)
            }
        )+
    };
}

arena_loaders! {
    load_asm_histories => asm_histories: AsmHistory;
    load_construction_recipes => construction_recipes: ConstructionRecipe;
    load_persistent_design_links => persistent_design_links: PersistentDesignLink;
    load_design_feature_timelines => design_feature_timelines: DesignFeatureTimeline;
    load_design_new_components => design_new_components: DesignNewComponent;
    load_design_derived_contexts => design_derived_contexts: DesignDerivedContext;
    load_design_timeline_groups => design_timeline_groups: DesignTimelineGroup;
    load_design_types => design_types: SegmentType;
    load_design_parameter_owners => design_parameter_owners: DesignParameterOwner;
    load_design_parameters => design_parameters: DesignParameter;
    load_design_parameter_scopes => design_parameter_scopes: DesignParameterScope;
    load_design_dimension_annotation_frames => design_dimension_annotation_frames: DesignDimensionAnnotationFrame;
    load_design_dimension_presentation_frames => design_dimension_presentation_frames: DesignDimensionPresentationFrame;
    load_design_dimension_locus_pairs => design_dimension_locus_pairs: crate::records::dimensions::DesignDimensionLocusPair;
    load_design_dimension_null_locus_pairs => design_dimension_null_locus_pairs: crate::records::dimension_null_locus_wire::Entry;
    load_design_construction_operand_groups => design_construction_operand_groups: DesignConstructionOperandGroup;
    load_design_face_operands => design_face_operands: DesignFaceOperand;
    load_design_body_recipe_operands => design_body_recipe_operands: DesignBodyRecipeOperand;
    load_design_face_source_groups => design_face_source_groups: DesignFaceSourceGroup;
    load_design_entity_selection_operands => design_entity_selection_operands: DesignEntitySelectionOperand;
    load_design_profile_curve_selections => design_profile_curve_selections: crate::records::topology::entity_selection::DesignProfileCurveSelection;
    load_design_edge_identity_operands => design_edge_identity_operands: DesignEdgeIdentityOperand;
    load_design_edge_operands => design_edge_operands: DesignEdgeOperand;
    load_design_edge_treatment_vertex_operands => design_edge_treatment_vertex_operands: DesignEdgeTreatmentVertexOperand;
    load_design_fillet_radius_groups => design_fillet_radius_groups: DesignFilletRadiusGroup;
    load_design_surface_trim_operations => design_surface_trim_operations: DesignSurfaceTrimOperation;
    load_design_placement_constructions => design_placement_constructions: DesignPlacementConstruction;
    load_design_sketch_placements => design_sketch_placements: DesignSketchPlacement;
    load_sketch_curve_identities => sketch_curve_identities: SketchCurveIdentity;
    load_sketch_points => sketch_points: SketchPoint;
    load_sketch_texts => sketch_texts: SketchText;
    load_sketch_surfaces => sketch_surfaces: SketchSurface;
    load_sketch_relations => sketch_relations: SketchRelation;
    load_sketch_derivations => sketch_derivations: SketchDerivation;
    load_design_parameter_companions => design_parameter_companions: DesignParameterCompanion;
    load_design_dimension_locus_groups => design_dimension_locus_groups: DesignDimensionLocusGroup;
    load_design_dimension_recipe_records => design_dimension_recipe_records: DesignDimensionRecipeRecord;
    load_design_sheet_metal_settings => design_sheet_metal_settings: crate::records::sheet_metal_settings::DesignSheetMetalSettings;
    load_design_body_bindings => design_body_bindings: DesignBodyBinding;
    load_design_joint_motions => design_joint_motions: crate::records::feature::joint_motion::DesignJointMotion;
    load_design_canvas_images => design_canvas_images: DesignCanvasImage;
    load_design_decal_images => design_decal_images: DesignDecalImage;
    load_design_mesh_features => design_mesh_features: DesignMeshFeature;
    load_design_inline_meshes => design_inline_meshes: DesignInlineMesh;
    load_design_component_occurrences => design_component_occurrences: DesignComponentOccurrence;
    load_design_component_naming_spaces => design_component_naming_spaces: DesignComponentNamingSpace;
    load_design_configurations => design_configurations: DesignConfiguration;
    load_xref_references => xref_references: XrefReference;
    load_persistent_subentity_tags => persistent_subentity_tags: PersistentSubentityTag;
    load_xref_designs => xref_designs: XrefDesign;
    load_body_visibilities => body_visibilities: BodyVisibility;
    load_cam_setups => cam_setups: ManufacturingSetup;
    load_cam_operations => cam_operations: ManufacturingOperation;
    load_cam_tools => cam_tools: ManufacturingTool;
    load_display_poses => display_poses: crate::records::scene::DisplayPose;
}

arena_iters! {
    iter_component_occurrences => design_component_occurrences: DesignComponentOccurrence;
    iter_xref_references => xref_references: XrefReference;
    iter_xref_designs => xref_designs: XrefDesign;
    iter_parameter_scopes => design_parameter_scopes: DesignParameterScope;
    iter_parameters => design_parameters: DesignParameter;
    iter_design_types => design_types: SegmentType;
    iter_component_naming_spaces => design_component_naming_spaces: DesignComponentNamingSpace;
}

cadmpeg_core::named_optional_field!(
    deserialize_scope_row_label,
    crate::records::identity::Located<String>,
    "label"
);

/// Minimal projection of a `design_parameter_scopes` row used by external-derive joins.
#[derive(Deserialize)]
pub struct ScopeRow {
    pub id: String,
    pub record_index: u64,
    #[serde(default)]
    pub kind: String,
    /// The custom label that the scope tail stores.
    #[serde(default, deserialize_with = "deserialize_scope_row_label")]
    pub label: Option<crate::records::identity::Located<String>>,
}

pub fn load_scope_rows(
    ctx: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::NativeNamespace,
) -> Result<Vec<ScopeRow>, cadmpeg_ir::NativeConvertError> {
    namespace.arena_as_for_decode(ctx, "design_parameter_scopes")
}

fn reload_arena_for_validate<T: serde::de::DeserializeOwned>(
    decode: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::NativeNamespace,
    name: &str,
    fragment: bool,
) -> Result<Vec<T>, cadmpeg_core::CodecError> {
    if !fragment {
        return namespace
            .arena_as_for_decode(decode, name)
            .map_err(Into::into);
    }
    let mut records = Vec::new();
    for record in namespace.arena_iter_as_for_decode(decode, name) {
        match record {
            Ok(record) => records.push(record),
            Err(error) => {
                let error = cadmpeg_core::CodecError::from(error);
                if matches!(error, cadmpeg_core::CodecError::ResourceLimit(_)) {
                    return Err(error);
                }
            }
        }
    }
    Ok(records)
}

pub fn load_face_operands_for_validate(
    decode: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::NativeNamespace,
    fragment: bool,
) -> Result<Vec<DesignFaceOperand>, cadmpeg_core::CodecError> {
    reload_arena_for_validate(decode, namespace, "design_face_operands", fragment)
}

pub fn load_edge_operands_for_validate(
    decode: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::NativeNamespace,
    fragment: bool,
) -> Result<Vec<DesignEdgeOperand>, cadmpeg_core::CodecError> {
    reload_arena_for_validate(decode, namespace, "design_edge_operands", fragment)
}

pub fn load_edge_treatment_vertex_operands_for_validate(
    decode: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::NativeNamespace,
    fragment: bool,
) -> Result<Vec<DesignEdgeTreatmentVertexOperand>, cadmpeg_core::CodecError> {
    reload_arena_for_validate(
        decode,
        namespace,
        "design_edge_treatment_vertex_operands",
        fragment,
    )
}

pub fn load_edge_identity_operands_for_validate(
    decode: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::NativeNamespace,
    fragment: bool,
) -> Result<Vec<DesignEdgeIdentityOperand>, cadmpeg_core::CodecError> {
    reload_arena_for_validate(decode, namespace, "design_edge_identity_operands", fragment)
}

pub fn load_body_recipe_operands_for_validate(
    decode: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::NativeNamespace,
    fragment: bool,
) -> Result<Vec<DesignBodyRecipeOperand>, cadmpeg_core::CodecError> {
    reload_arena_for_validate(decode, namespace, "design_body_recipe_operands", fragment)
}

pub fn load_body_visibilities_raw(
    namespace: &cadmpeg_ir::NativeNamespace,
) -> Result<Vec<BodyVisibility>, cadmpeg_ir::NativeConvertError> {
    namespace.arena_as("body_visibilities")
}

pub fn load_configurations_raw(
    namespace: &cadmpeg_ir::NativeNamespace,
) -> Result<Vec<DesignConfiguration>, cadmpeg_ir::NativeConvertError> {
    namespace.arena_as("design_configurations")
}

pub fn load_xref_references_raw(
    namespace: &cadmpeg_ir::NativeNamespace,
) -> Result<Vec<XrefReference>, cadmpeg_ir::NativeConvertError> {
    namespace.arena_as("xref_references")
}

pub fn load_component_occurrences_raw(
    namespace: &cadmpeg_ir::NativeNamespace,
) -> Result<Vec<DesignComponentOccurrence>, cadmpeg_ir::NativeConvertError> {
    namespace.arena_as("design_component_occurrences")
}

pub fn load_cam_tool_documents_raw(
    namespace: &cadmpeg_ir::NativeNamespace,
) -> Result<Vec<crate::records::cam::CamToolDocument>, cadmpeg_ir::NativeConvertError> {
    namespace.arena_as("cam_tool_documents")
}

pub fn arena_json_values(
    namespace: &cadmpeg_ir::NativeNamespace,
    name: &str,
) -> Result<Vec<serde_json::Value>, cadmpeg_ir::NativeConvertError> {
    namespace.arena_as(name)
}

pub fn native_to_json_value(native: &F3dNative) -> Result<serde_json::Value, serde_json::Error> {
    cadmpeg_core::serde_erase::json::to_value(native)
}

pub fn native_from_json_value(value: serde_json::Value) -> Result<F3dNative, serde_json::Error> {
    cadmpeg_core::serde_erase::json::from_value(value)
}

pub fn native_to_json_string(native: &F3dNative) -> Result<String, serde_json::Error> {
    cadmpeg_core::serde_erase::json::to_string(native)
}

pub fn native_from_json_str(json: &str) -> Result<F3dNative, serde_json::Error> {
    serde_json::from_str(json)
}

pub fn parameter_scopes_to_json_value(
    scopes: &[DesignParameterScope],
) -> Result<serde_json::Value, serde_json::Error> {
    cadmpeg_core::serde_erase::json::to_value(scopes)
}

pub fn parameter_scope_to_json_value(
    scope: &DesignParameterScope,
) -> Result<serde_json::Value, serde_json::Error> {
    cadmpeg_core::serde_erase::json::to_value(scope)
}

pub fn parameter_scope_from_json_value(
    value: serde_json::Value,
) -> Result<DesignParameterScope, serde_json::Error> {
    cadmpeg_core::serde_erase::json::from_value(value)
}

pub fn set_parameter_scopes_arena(
    ctx: &DecodeContext<'_>,
    namespace: &mut cadmpeg_ir::NativeNamespace,
    scopes: &[DesignParameterScope],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    namespace.set_arena(ctx, "design_parameter_scopes", scopes)
}

#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;
pub mod topology_faults;
