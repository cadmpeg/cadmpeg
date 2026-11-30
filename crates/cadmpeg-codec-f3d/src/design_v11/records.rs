// SPDX-License-Identifier: Apache-2.0
//! The stored records that the design layer of a Fusion document reads.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeNamespace;

use crate::design::decode::placement_construction::work_planes::foot_origin_placements;
use crate::design::features::Feature;
use crate::design::sketches::{Sketches, Sources};
use crate::native::F3dNative;
use crate::records::bodies::DesignBodyBinding;
use crate::records::canvas::DesignCanvasImage;
use crate::records::configuration::DesignConfiguration;
use crate::records::decal::DesignDecalImage;
use crate::records::dimension_locus_arenas::{
    DesignDimensionLocusPairs, DesignDimensionNullLocusPairs,
};
use crate::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionLocusGroup, DesignDimensionLocusPair,
    DesignDimensionPresentationFrame, DesignDimensionRecipeRecord,
};
use crate::records::entity_header::{DesignFeatureTimeline, SegmentType};
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::feature::joint_motion::DesignJointMotion;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::surface_ops::DesignSurfaceTrimOperation;
use crate::records::mesh::DesignMeshFeature;
use crate::records::parameters::{DesignParameter, DesignParameterCompanion, DesignParameterOwner};
use crate::records::placement_construction::DesignPlacementConstruction;
use crate::records::sheet_metal_settings::DesignSheetMetalSettings;
use crate::records::sketch_geometry::{
    SketchCurveIdentity, SketchPoint, SketchSurface, SketchText,
};
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::sketch_relations::SketchRelation;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::edge_identity::{DesignEdgeIdentityOperand, DesignEdgeOperand};
use crate::records::topology::entity_selection::{
    DesignEntitySelectionOperand, DesignProfileCurveSelection,
};
use crate::records::topology::face::{DesignFaceOperand, DesignFaceSourceGroup};
use crate::records::topology::fillet::DesignFilletRadiusGroup;
use crate::records::xref::XrefReference;

/// The native arena that holds the ASM histories.
pub(super) const HISTORIES: &str = "asm_histories";

macro_rules! declare_records {
    ($($field:ident: $record:ty, |$held:ident| $id:expr;)*) => {
        /// The records that the design layer reads, each arena in the order of
        /// its ids.
        #[derive(Default)]
        pub(crate) struct Records {
            $(pub(super) $field: Vec<$record>,)*
            pub(super) design_dimension_locus_pairs: DesignDimensionLocusPairs,
            pub(super) design_dimension_null_locus_pairs: DesignDimensionNullLocusPairs,
            pub(super) design_configurations: Vec<DesignConfiguration>,
            /// Whether the document stores an ASM history.
            pub(super) stored_histories: bool,
        }

        impl Records {
            /// The records of a merged archive.
            pub(super) fn load(
                ctx: &DecodeContext<'_>,
                namespace: &NativeNamespace,
            ) -> Result<Self, CodecError> {
                Ok(Self {
                    $($field: namespace.arena_as_for_decode(ctx, stringify!($field))?,)*
                    design_dimension_locus_pairs: namespace
                        .arena_as_for_decode::<DesignDimensionLocusPair>(
                            ctx,
                            "design_dimension_locus_pairs",
                        )?
                        .try_into()
                        .map_err(cadmpeg_ir::NativeConvertError::InvalidCollection)?,
                    design_dimension_null_locus_pairs: DesignDimensionNullLocusPairs::from_entries(
                        namespace.arena_as_for_decode(ctx, "design_dimension_null_locus_pairs")?,
                    )?,
                    design_configurations: namespace
                        .arena_as_for_decode(ctx, "design_configurations")?,
                    stored_histories: namespace
                        .arenas()
                        .iter()
                        .any(|(name, records)| name.as_str() == HISTORIES && !records.is_empty()),
                })
            }
        }

        impl From<F3dNative> for Records {
            fn from(mut native: F3dNative) -> Self {
                $(
                    let id: fn(&$record) -> &str = |$held| $id;
                    native.$field.sort_by(|left, right| id(left).cmp(id(right)));
                )*
                Self {
                    $($field: native.$field,)*
                    design_dimension_locus_pairs: native.design_dimension_locus_pairs,
                    design_dimension_null_locus_pairs: native.design_dimension_null_locus_pairs,
                    design_configurations: native.design_configurations,
                    stored_histories: !native.asm_histories.is_empty(),
                }
            }
        }
    };
}

declare_records! {
    design_feature_timelines: DesignFeatureTimeline, |record| record.id();
    design_types: SegmentType, |record| record.id();
    design_parameter_scopes: DesignParameterScope, |record| &record.id;
    design_parameter_owners: DesignParameterOwner, |record| record.id();
    design_parameters: DesignParameter, |record| &record.id;
    design_dimension_annotation_frames: DesignDimensionAnnotationFrame, |record| &record.id;
    design_dimension_presentation_frames: DesignDimensionPresentationFrame, |record| &record.id;
    design_construction_operand_groups: DesignConstructionOperandGroup, |record| &record.id;
    design_face_operands: DesignFaceOperand, |record| &record.id;
    design_face_source_groups: DesignFaceSourceGroup, |record| &record.id;
    design_entity_selection_operands: DesignEntitySelectionOperand, |record| &record.id;
    design_profile_curve_selections: DesignProfileCurveSelection, |record| &record.id;
    design_edge_identity_operands: DesignEdgeIdentityOperand, |record| &record.id;
    design_edge_operands: DesignEdgeOperand, |record| &record.id;
    design_fillet_radius_groups: DesignFilletRadiusGroup, |record| &record.id;
    design_surface_trim_operations: DesignSurfaceTrimOperation, |record| &record.id;
    design_placement_constructions: DesignPlacementConstruction, |record| &record.id;
    design_sketch_placements: DesignSketchPlacement, |record| &record.id;
    sketch_curve_identities: SketchCurveIdentity, |record| &record.id;
    sketch_points: SketchPoint, |record| &record.id;
    sketch_texts: SketchText, |record| &record.id;
    sketch_surfaces: SketchSurface, |record| &record.id;
    sketch_relations: SketchRelation, |record| &record.id;
    design_parameter_companions: DesignParameterCompanion, |record| record.id();
    design_dimension_locus_groups: DesignDimensionLocusGroup, |record| &record.id;
    design_dimension_recipe_records: DesignDimensionRecipeRecord, |record| &record.id;
    design_sheet_metal_settings: DesignSheetMetalSettings, |record| record.id();
    design_body_bindings: DesignBodyBinding, |record| record.id();
    design_joint_motions: DesignJointMotion, |record| &record.id;
    design_canvas_images: DesignCanvasImage, |record| &record.id;
    design_decal_images: DesignDecalImage, |record| &record.id;
    design_mesh_features: DesignMeshFeature, |record| &record.id;
    design_component_occurrences: DesignComponentOccurrence, |record| &record.id;
    xref_references: XrefReference, |record| &record.id;
}

impl Records {
    /// The sketches of the records, whose planar sketches hold no profile.
    pub(super) fn sketches(
        &self,
        ctx: &DecodeContext<'_>,
        features: &[Feature<'_>],
        linear_tolerance: f64,
    ) -> Result<Sketches, CodecError> {
        let foot_origin = foot_origin_placements(
            &self.design_sketch_placements,
            &self.design_parameter_scopes,
            &self.design_placement_constructions,
        );
        crate::design::sketches::read(
            ctx,
            &Sources {
                features,
                placements: &self.design_sketch_placements,
                foot_origin: &foot_origin,
                points: &self.sketch_points,
                curves: &self.sketch_curve_identities,
                texts: &self.sketch_texts,
                surfaces: &self.sketch_surfaces,
                relations: &self.sketch_relations,
                parameters: &self.design_parameters,
                owners: &self.design_parameter_owners,
                companions: &self.design_parameter_companions,
                pairs: &self.design_dimension_locus_pairs,
                null_pairs: &self.design_dimension_null_locus_pairs,
                groups: &self.design_dimension_locus_groups,
                annotation_frames: &self.design_dimension_annotation_frames,
                presentation_frames: &self.design_dimension_presentation_frames,
                recipe_records: &self.design_dimension_recipe_records,
                linear_tolerance,
            },
            &mut Vec::new(),
        )
    }
}
