// SPDX-License-Identifier: Apache-2.0
//! The stored records that the design layer of a Fusion document reads.

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeNamespace;

use crate::history_records::AsmHistory;
use crate::native::F3dNative;
use crate::records::bodies::DesignBodyBinding;
use crate::records::canvas::DesignCanvasImage;
use crate::records::decal::DesignDecalImage;
use crate::records::entity_header::{DesignFeatureTimeline, SegmentType};
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::feature::joint_motion::DesignJointMotion;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::surface_ops::DesignSurfaceTrimOperation;
use crate::records::mesh::DesignMeshFeature;
use crate::records::parameters::{DesignParameter, DesignParameterOwner};
use crate::records::placement_construction::DesignPlacementConstruction;
use crate::records::sheet_metal_settings::DesignSheetMetalSettings;
use crate::records::sketch_geometry::{SketchCurveIdentity, SketchPoint};
use crate::records::sketch_placement::DesignSketchPlacement;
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
            /// Whether the document stores an ASM history.
            pub(super) stored_histories: bool,
            /// The native ids of the ASM history states that hold a body.
            /// The records of a merged archive name none.
            pub(super) body_states: BTreeSet<String>,
        }

        impl Records {
            /// The records of a merged archive.
            pub(super) fn load(
                ctx: &DecodeContext<'_>,
                namespace: &NativeNamespace,
            ) -> Result<Self, CodecError> {
                Ok(Self {
                    $($field: namespace.arena_as_for_decode(ctx, stringify!($field))?,)*
                    stored_histories: namespace
                        .arenas()
                        .iter()
                        .any(|(name, records)| name.as_str() == HISTORIES && !records.is_empty()),
                    body_states: BTreeSet::new(),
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
                    stored_histories: !native.asm_histories.is_empty(),
                    body_states: native
                        .asm_histories
                        .iter()
                        .flat_map(AsmHistory::body_states)
                        .map(str::to_owned)
                        .collect(),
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
    design_sheet_metal_settings: DesignSheetMetalSettings, |record| record.id();
    design_body_bindings: DesignBodyBinding, |record| record.id();
    design_joint_motions: DesignJointMotion, |record| &record.id;
    design_canvas_images: DesignCanvasImage, |record| &record.id;
    design_decal_images: DesignDecalImage, |record| &record.id;
    design_mesh_features: DesignMeshFeature, |record| &record.id;
    design_component_occurrences: DesignComponentOccurrence, |record| &record.id;
    xref_references: XrefReference, |record| &record.id;
}
