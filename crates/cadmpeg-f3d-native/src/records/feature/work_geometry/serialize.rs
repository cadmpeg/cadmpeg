// SPDX-License-Identifier: Apache-2.0
//! Borrowed wire views for persistent work geometry.

use super::{
    DesignVertexRecipe, DesignWorkPlaneConstruction, DesignWorkPointInput,
    DesignWorkPointInputCarrier, DesignWorkPointOriginPlaneSelection,
    DesignWorkPointPlaneSelection, DesignWorkPointSketchPointSelection, OriginPlaneSelectionRef,
    PlaneSelectionRef, SketchPointSelectionRef, VertexRecipeRef, WorkPointInputRef,
};
use serde::{Serialize, Serializer};

impl Serialize for DesignVertexRecipe {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        VertexRecipeRef {
            record_index: self.record_index(),
            byte_offset: self.byte_offset(),
            class_tag: self.class_tag.as_str(),
            paired_byte_offset: self.paired_byte_offset,
            paired_class_tag: self.paired_class_tag.as_str(),
            recipe_record_index: self.recipe_record_index(),
            recipe_record_byte_offset: self.recipe_record_byte_offset,
            recipe_id: &self.recipe_id,
            recipe_prefix_offset: self.recipe_prefix_offset(),
            recipe_prefix_bytes: (&self.recipe_prefix_bytes).into(),
            recipe_references: &self.recipe_references,
            recipe_program_offset: self.recipe_program_offset,
            recipe_program: &self.recipe_program,
            recipe_state_id: self.resolution.map(|resolution| resolution.state_id),
            resolved_vertex_slot: self
                .resolution
                .map(super::DesignVertexResolution::vertex_slot),
            next_record_index: self.next_record_index(),
            next_byte_offset: self.next_byte_offset,
        }
        .serialize(serializer)
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum WorkPointCarrierRef<'a> {
    EdgeRecipe {
        operand_id: &'a str,
    },
    VertexRecipe {
        recipe: &'a DesignVertexRecipe,
    },
    WorkPlane {
        selection: PlaneSelectionRef<'a>,
    },
    OriginPlane {
        selection: OriginPlaneSelectionRef<'a>,
    },
    SketchPoint {
        selection: SketchPointSelectionRef<'a>,
    },
}

impl<'a> OriginPlaneSelectionRef<'a> {
    fn new(selection: &'a DesignWorkPointOriginPlaneSelection, record_index: u32) -> Self {
        Self {
            header: selection.header.wire_ref(record_index, 29),
            primary_identity: selection.primary_identity,
            primary_identity_offset: selection.primary_identity_offset(),
            plane: selection.plane,
        }
    }
}

impl<'a> PlaneSelectionRef<'a> {
    fn new(selection: &'a DesignWorkPointPlaneSelection, record_index: u32) -> Self {
        Self {
            header: selection.header.wire_ref(record_index, 29),
            primary_identity: selection.primary_identity,
            primary_identity_offset: selection.primary_identity_offset(),
            work_plane_scope_record_index: selection.work_plane_scope_record_index,
        }
    }
}

impl<'a> SketchPointSelectionRef<'a> {
    fn new(selection: &'a DesignWorkPointSketchPointSelection, record_index: u32) -> Self {
        let frame_len = cadmpeg_core::decode::u64_from_index(selection.identity_form.len());
        Self {
            header: selection.header.wire_ref(record_index, frame_len),
            identity_form: selection.identity_form,
            sketch_record_index: selection.sketch_record_index,
            sketch_record_index_offset: selection.sketch_record_index_offset(),
            point_persistent_id: selection.point_persistent_id,
            point_persistent_id_offset: selection.point_persistent_id_offset(),
            point_native_id: &selection.point_native_id,
        }
    }
}

impl Serialize for DesignWorkPointInput {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let carrier = self.carrier.as_deref().map(|carrier| match carrier {
            DesignWorkPointInputCarrier::EdgeRecipe { operand_id } => {
                WorkPointCarrierRef::EdgeRecipe { operand_id }
            }
            DesignWorkPointInputCarrier::VertexRecipe { recipe } => {
                WorkPointCarrierRef::VertexRecipe { recipe }
            }
            DesignWorkPointInputCarrier::WorkPlane { selection } => {
                WorkPointCarrierRef::WorkPlane {
                    selection: PlaneSelectionRef::new(selection, self.record_index),
                }
            }
            DesignWorkPointInputCarrier::OriginPlane { selection } => {
                WorkPointCarrierRef::OriginPlane {
                    selection: OriginPlaneSelectionRef::new(selection, self.record_index),
                }
            }
            DesignWorkPointInputCarrier::SketchPoint { selection } => {
                WorkPointCarrierRef::SketchPoint {
                    selection: SketchPointSelectionRef::new(selection, self.record_index),
                }
            }
        });
        WorkPointInputRef {
            record_index: self.record_index,
            reference_offset: self.reference_offset,
            carrier,
        }
        .serialize(serializer)
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum WorkPlaneConstructionRef<'a> {
    ThreePoint {
        placement_record_index: u32,
        inputs: &'a [DesignVertexRecipe; 3],
    },
}

impl Serialize for DesignWorkPlaneConstruction {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        WorkPlaneConstructionRef::ThreePoint {
            placement_record_index: self.placement_record_index,
            inputs: &self.inputs,
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
mod tests {
    use super::{DesignVertexRecipe, DesignWorkPlaneConstruction, DesignWorkPointInput};
    use cadmpeg_core::serde_erase::json;
    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize)]
    struct Record<T> {
        id: String,
        value: T,
    }

    fn vertex_recipe() -> cadmpeg_core::serde_erase::json::Value {
        cadmpeg_core::json!({
            "record_index": 2,
            "byte_offset": 10,
            "class_tag": "369",
            "paired_byte_offset": 20,
            "paired_class_tag": "261",
            "recipe_record_index": 5,
            "recipe_record_byte_offset": 30,
            "recipe_id": "f3d:design:recipe#1",
            "recipe_prefix_offset": 41,
            "recipe_prefix_bytes": "00ff",
            "recipe_references": [],
            "recipe_program_offset": 43,
            "recipe_program": [0],
            "next_record_index": 7,
            "next_byte_offset": 50
        })
    }

    #[track_caller]
    fn assert_stored_form<T: Serialize + serde::de::DeserializeOwned>(
        id: &str,
        value: &cadmpeg_core::serde_erase::json::Value,
    ) {
        cadmpeg_test_support::native_serialization::assert_native_limit_of::<Record<T>>(
            cadmpeg_core::json!({"id": id, "value": value}),
        );
    }

    #[test]
    fn a_vertex_recipe_keeps_its_stored_form() {
        assert_stored_form::<DesignVertexRecipe>("f3d:design:vertex-recipe#1", &vertex_recipe());
    }

    #[test]
    fn a_work_point_input_keeps_its_stored_form() {
        assert_stored_form::<DesignWorkPointInput>(
            "f3d:design:work-point-input#1",
            &cadmpeg_core::json!({
                "record_index": 2,
                "reference_offset": 12,
                "carrier": {"kind": "vertex_recipe", "recipe": vertex_recipe()}
            }),
        );
    }

    #[test]
    fn a_work_plane_construction_keeps_its_stored_form() {
        let recipe = vertex_recipe();
        assert_stored_form::<DesignWorkPlaneConstruction>(
            "f3d:design:work-plane-construction#1",
            &cadmpeg_core::json!({
                "kind": "three_point",
                "placement_record_index": 9,
                "inputs": [recipe, recipe, recipe]
            }),
        );
    }
}
