// SPDX-License-Identifier: Apache-2.0
//! The stored records that the design layer of a Fusion document reads.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeNamespace;

use crate::design::decode::placement_construction::work_planes::foot_origin_placements;
use crate::design::features::Feature;
use crate::design::sketches::{Sketches, Sources};
use crate::history_records::AsmHistory;
use crate::ids::document_prefix;
use crate::native::F3dNative;
use crate::records::bodies::{BodyVisibility, DesignBodyBinding};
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
use crate::records::feature::new_component::DesignNewComponent;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::surface_ops::DesignSurfaceTrimOperation;
use crate::records::feature::timeline_group::DesignTimelineGroup;
use crate::records::feature::work_geometry::DesignEdgeTreatmentVertexOperand;
use crate::records::mesh::DesignMeshFeature;
use crate::records::parameters::{DesignParameter, DesignParameterCompanion, DesignParameterOwner};
use crate::records::placement_construction::DesignPlacementConstruction;
use crate::records::sheet_metal_settings::DesignSheetMetalSettings;
use crate::records::sketch_geometry::{
    SketchCurveIdentity, SketchDerivation, SketchPoint, SketchSurface, SketchText,
};
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::sketch_relations::SketchRelation;
use crate::records::topology::body_recipe::DesignBodyRecipeOperand;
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
            pub(crate) design_parameter_scopes: Vec<DesignParameterScope>,
            pub(super) design_dimension_locus_pairs: DesignDimensionLocusPairs,
            pub(super) design_dimension_null_locus_pairs: DesignDimensionNullLocusPairs,
            pub(super) design_configurations: Vec<DesignConfiguration>,
            pub(super) histories: Vec<AsmHistory>,
            /// Whether the document stores an ASM history.
            pub(super) stored_histories: bool,
            /// The native ids of the ASM history states that hold a body.
            /// The records of a merged archive name those of the root document.
            pub(crate) body_states: BTreeSet<String>,
        }

        impl Records {
            pub(crate) fn reads(arena: &str) -> bool {
                matches!(arena, $(stringify!($field) |)* "design_parameter_scopes"
                    | "design_dimension_locus_pairs" | "design_dimension_null_locus_pairs"
                    | "design_configurations" | HISTORIES)
            }

            /// The records of a merged archive.
            pub(crate) fn load(
                ctx: &DecodeContext<'_>,
                namespace: &NativeNamespace,
            ) -> Result<Self, CodecError> {
                let histories: Vec<AsmHistory> = namespace.arena_as_for_decode(ctx, HISTORIES)?;
                let body_states = histories
                    .iter()
                    .filter(|history| crate::ids::document_prefix(&history.id).is_empty())
                    .flat_map(AsmHistory::body_states)
                    .map(str::to_owned)
                    .collect();
                Ok(Self {
                    $($field: namespace.arena_as_for_decode(ctx, stringify!($field))?,)*
                    design_parameter_scopes: namespace.arena_as_for_decode(ctx, "design_parameter_scopes")?,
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
                    body_states,
                    histories,
                })
            }
        }

        impl From<F3dNative> for Records {
            fn from(mut native: F3dNative) -> Self {
                native.design_parameter_scopes.sort_by(|left, right| left.id.cmp(&right.id));
                $(
                    let id: fn(&$record) -> &str = |$held| $id;
                    native.$field.sort_by(|left, right| id(left).cmp(id(right)));
                )*
                Self {
                    $($field: native.$field,)*
                    design_parameter_scopes: native.design_parameter_scopes,
                    design_dimension_locus_pairs: native.design_dimension_locus_pairs,
                    design_dimension_null_locus_pairs: native.design_dimension_null_locus_pairs,
                    design_configurations: native.design_configurations,
                    stored_histories: !native.asm_histories.is_empty(),
                    body_states: native
                        .asm_histories
                        .iter()
                        .flat_map(AsmHistory::body_states)
                        .map(str::to_owned)
                        .collect(),
                    histories: native.asm_histories,
                }
            }
        }
    };
}

declare_records! {
    design_feature_timelines: DesignFeatureTimeline, |record| record.id();
    design_new_components: DesignNewComponent, |record| &record.id;
    design_timeline_groups: DesignTimelineGroup, |record| &record.id;
    design_types: SegmentType, |record| record.id();
    design_parameter_owners: DesignParameterOwner, |record| record.id();
    design_parameters: DesignParameter, |record| &record.id;
    design_dimension_annotation_frames: DesignDimensionAnnotationFrame, |record| &record.id;
    design_dimension_presentation_frames: DesignDimensionPresentationFrame, |record| &record.id;
    design_construction_operand_groups: DesignConstructionOperandGroup, |record| &record.id;
    design_face_operands: DesignFaceOperand, |record| &record.id;
    design_body_recipe_operands: DesignBodyRecipeOperand, |record| &record.id;
    design_face_source_groups: DesignFaceSourceGroup, |record| &record.id;
    design_entity_selection_operands: DesignEntitySelectionOperand, |record| &record.id;
    design_profile_curve_selections: DesignProfileCurveSelection, |record| &record.id;
    design_edge_identity_operands: DesignEdgeIdentityOperand, |record| &record.id;
    design_edge_operands: DesignEdgeOperand, |record| &record.id;
    design_edge_treatment_vertex_operands: DesignEdgeTreatmentVertexOperand, |record| &record.id;
    design_fillet_radius_groups: DesignFilletRadiusGroup, |record| &record.id;
    design_surface_trim_operations: DesignSurfaceTrimOperation, |record| &record.id;
    design_placement_constructions: DesignPlacementConstruction, |record| &record.id;
    design_sketch_placements: DesignSketchPlacement, |record| &record.id;
    sketch_curve_identities: SketchCurveIdentity, |record| &record.id;
    sketch_points: SketchPoint, |record| &record.id;
    sketch_texts: SketchText, |record| &record.id;
    sketch_surfaces: SketchSurface, |record| &record.id;
    sketch_relations: SketchRelation, |record| &record.id;
    sketch_derivations: SketchDerivation, |record| &record.id;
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
    body_visibilities: BodyVisibility, |record| record.id();
}

/// The records of an arena by the document that holds them.
struct ByDocument<'a, T>(HashMap<&'a str, Vec<&'a [T]>>);

impl<'a, T: Clone> ByDocument<'a, T> {
    fn new(records: &'a [T], id: impl Fn(&T) -> &str) -> Self {
        let mut runs = HashMap::<_, Vec<_>>::new();
        for run in
            records.chunk_by(|left, right| document_prefix(id(left)) == document_prefix(id(right)))
        {
            runs.entry(document_prefix(id(&run[0])))
                .or_default()
                .push(run);
        }
        Self(runs)
    }

    /// The records of `document`, in the order of the arena.
    fn of(&self, document: &str) -> Cow<'a, [T]> {
        match self.0.get(document).map(Vec::as_slice) {
            None => Cow::Borrowed(&[]),
            Some([run]) => Cow::Borrowed(run),
            Some(runs) => Cow::Owned(runs.concat()),
        }
    }
}

impl Records {
    /// The sketches of the records, whose planar sketches hold no profile.
    /// The sketches of each document are read alone, at the linear tolerance
    /// of the document: the one `members` states by its prefix, or else
    /// `linear_tolerance`.
    pub(super) fn sketches(
        &self,
        ctx: &DecodeContext<'_>,
        features: &[Feature<'_>],
        linear_tolerance: f64,
        members: &HashMap<String, f64>,
    ) -> Result<Sketches, CodecError> {
        let foot_origin = foot_origin_placements(
            &self.design_sketch_placements,
            &self.design_parameter_scopes,
            &self.design_placement_constructions,
        );
        let features = ByDocument::new(features, |record| &record.scope.id);
        let placements = ByDocument::new(&self.design_sketch_placements, |record| &record.id);
        let points = ByDocument::new(&self.sketch_points, |record| &record.id);
        let curves = ByDocument::new(&self.sketch_curve_identities, |record| &record.id);
        let texts = ByDocument::new(&self.sketch_texts, |record| &record.id);
        let surfaces = ByDocument::new(&self.sketch_surfaces, |record| &record.id);
        let relations = ByDocument::new(&self.sketch_relations, |record| &record.id);
        let parameters = ByDocument::new(&self.design_parameters, |record| &record.id);
        let owners = ByDocument::new(&self.design_parameter_owners, |record| record.id());
        let companions = ByDocument::new(&self.design_parameter_companions, |record| record.id());
        let pairs = ByDocument::new(&self.design_dimension_locus_pairs, |record| &record.id);
        let null_pairs =
            ByDocument::new(&self.design_dimension_null_locus_pairs, |record| &record.id);
        let groups = ByDocument::new(&self.design_dimension_locus_groups, |record| &record.id);
        let annotation_frames =
            ByDocument::new(&self.design_dimension_annotation_frames, |record| {
                &record.id
            });
        let presentation_frames =
            ByDocument::new(&self.design_dimension_presentation_frames, |record| {
                &record.id
            });
        let recipe_records =
            ByDocument::new(&self.design_dimension_recipe_records, |record| &record.id);
        let mut out = Sketches::default();
        for &document in placements.0.keys().collect::<BTreeSet<_>>() {
            let read = crate::design::sketches::read(
                ctx,
                &Sources {
                    features: &features.of(document),
                    placements: &placements.of(document),
                    foot_origin: &foot_origin,
                    points: &points.of(document),
                    curves: &curves.of(document),
                    texts: &texts.of(document),
                    surfaces: &surfaces.of(document),
                    relations: &relations.of(document),
                    parameters: &parameters.of(document),
                    owners: &owners.of(document),
                    companions: &companions.of(document),
                    pairs: &pairs.of(document),
                    null_pairs: &null_pairs.of(document),
                    groups: &groups.of(document),
                    annotation_frames: &annotation_frames.of(document),
                    presentation_frames: &presentation_frames.of(document),
                    recipe_records: &recipe_records.of(document),
                    linear_tolerance: members.get(document).copied().unwrap_or(linear_tolerance),
                },
                &mut Vec::new(),
            )?;
            out.append(read);
        }
        out.sort();
        Ok(out)
    }
}
