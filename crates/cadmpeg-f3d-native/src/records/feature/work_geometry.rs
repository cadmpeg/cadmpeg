// SPDX-License-Identifier: Apache-2.0
//! Work axes, work points, work planes and the vertex recipes they resolve through.

pub mod joint_origin;

use crate::records::topology::entity_selection::SelectionSerializationForm;
use cadmpeg_ir::native::bytes::NativeBytes;

use cadmpeg_core::decode::u64_from_index;

use crate::records::dimensions::DesignRecipeReference;
use crate::records::mesh::DesignRelaxedGuidText;
use crate::records::references::DesignClassTag;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

pub const POINT_DATA_TYPE_GUID: &str = "69EE2FA7-BCC7-449E-9CA9-976CEFDFED44";
pub const POINT_DIRECTION_TYPE_GUID: &str = "F2A7590D-6654-4674-B393-A2AEF4FEC48A";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointDirectionVersion {
    pub tangent_prefix: bool,
    pub tangent: bool,
}

impl PointDirectionVersion {
    pub fn new(version: u32) -> Option<Self> {
        let (tangent_prefix, tangent) = match version {
            1 => (false, false),
            2 => (false, true),
            4 => (true, true),
            _ => return None,
        };
        Some(Self {
            tangent_prefix,
            tangent,
        })
    }
}

cadmpeg_core::named_optional_field!(
    deserialize_carrier,
    Box<DesignWorkPointInputCarrierWire>,
    "carrier"
);
cadmpeg_core::named_optional_field!(deserialize_recipe_state_id, i64, "recipe_state_id");
cadmpeg_core::named_optional_field!(
    deserialize_resolved_vertex_slot,
    i64,
    "resolved_vertex_slot"
);
/// One source-record reference used by a `WorkPoint` construction rule.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DesignWorkPointInputWire")]
pub struct DesignWorkPointInput {
    /// Referenced Design record index.
    record_index: u32,
    /// Byte offset of the serialized reference target.
    pub reference_offset: u64,
    /// Exact source carrier selected by this reference, when decoded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    carrier: Option<Box<DesignWorkPointInputCarrier>>,
}

impl DesignWorkPointInput {
    pub fn try_new(
        record_index: u32,
        reference_offset: u64,
        carrier: Option<Box<DesignWorkPointInputCarrier>>,
    ) -> Result<Self, String> {
        if matches!(
            carrier.as_deref(),
            Some(
                DesignWorkPointInputCarrier::WorkPlane { .. }
                    | DesignWorkPointInputCarrier::OriginPlane { .. }
                    | DesignWorkPointInputCarrier::SketchPoint { .. }
            )
        ) && record_index.checked_add(4).is_none()
        {
            return Err("carrier record indices overflow input record_index".into());
        }
        Ok(Self {
            record_index,
            reference_offset,
            carrier,
        })
    }
    pub fn record_index(&self) -> u32 {
        self.record_index
    }
    pub fn carrier(&self) -> Option<&DesignWorkPointInputCarrier> {
        self.carrier.as_deref()
    }
}

/// Serialized `DesignWorkPointInput` columns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DesignWorkPointInputWire {
    /// Referenced Design record index.
    record_index: u32,
    /// Byte offset of the serialized reference target.
    reference_offset: u64,
    /// Exact source carrier selected by this reference, when decoded.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_carrier"
    )]
    carrier: Option<Box<DesignWorkPointInputCarrierWire>>,
}

impl TryFrom<DesignWorkPointInputWire> for DesignWorkPointInput {
    type Error = String;
    fn try_from(wire: DesignWorkPointInputWire) -> Result<Self, String> {
        let carrier = wire
            .carrier
            .map(|carrier| carrier.into_model(wire.record_index))
            .transpose()?
            .map(Box::new);
        Self::try_new(wire.record_index, wire.reference_offset, carrier)
    }
}

impl From<DesignWorkPointInput> for DesignWorkPointInputWire {
    fn from(value: DesignWorkPointInput) -> Self {
        Self {
            record_index: value.record_index,
            reference_offset: value.reference_offset,
            carrier: value
                .carrier
                .map(|carrier| Box::new((*carrier).into_wire(value.record_index))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesignWorkPointInputCarrier {
    EdgeRecipe {
        operand_id: String,
    },
    VertexRecipe {
        recipe: DesignVertexRecipe,
    },
    WorkPlane {
        selection: DesignWorkPointPlaneSelection,
    },
    OriginPlane {
        selection: DesignWorkPointOriginPlaneSelection,
    },
    SketchPoint {
        selection: DesignWorkPointSketchPointSelection,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum DesignWorkPointInputCarrierWire {
    EdgeRecipe {
        operand_id: String,
    },
    VertexRecipe {
        recipe: DesignVertexRecipe,
    },
    WorkPlane {
        selection: DesignWorkPointPlaneSelectionDraft,
    },
    OriginPlane {
        selection: DesignWorkPointOriginPlaneSelectionDraft,
    },
    SketchPoint {
        selection: DesignWorkPointSketchPointSelectionDraft,
    },
}

impl DesignWorkPointInputCarrierWire {
    fn into_model(self, record_index: u32) -> Result<DesignWorkPointInputCarrier, String> {
        Ok(match self {
            Self::EdgeRecipe { operand_id } => {
                DesignWorkPointInputCarrier::EdgeRecipe { operand_id }
            }
            Self::VertexRecipe { recipe } => DesignWorkPointInputCarrier::VertexRecipe { recipe },
            Self::WorkPlane { selection } => DesignWorkPointInputCarrier::WorkPlane {
                selection: DesignWorkPointPlaneSelection::try_new(record_index, selection)?,
            },
            Self::OriginPlane { selection } => DesignWorkPointInputCarrier::OriginPlane {
                selection: DesignWorkPointOriginPlaneSelection::try_new(record_index, selection)?,
            },
            Self::SketchPoint { selection } => DesignWorkPointInputCarrier::SketchPoint {
                selection: DesignWorkPointSketchPointSelection::try_new(record_index, selection)?,
            },
        })
    }
}

impl DesignWorkPointInputCarrier {
    fn into_wire(self, record_index: u32) -> DesignWorkPointInputCarrierWire {
        match self {
            Self::EdgeRecipe { operand_id } => {
                DesignWorkPointInputCarrierWire::EdgeRecipe { operand_id }
            }
            Self::VertexRecipe { recipe } => {
                DesignWorkPointInputCarrierWire::VertexRecipe { recipe }
            }
            Self::WorkPlane { selection } => DesignWorkPointInputCarrierWire::WorkPlane {
                selection: selection.into_draft(record_index),
            },
            Self::OriginPlane { selection } => DesignWorkPointInputCarrierWire::OriginPlane {
                selection: selection.into_draft(record_index),
            },
            Self::SketchPoint { selection } => DesignWorkPointInputCarrierWire::SketchPoint {
                selection: selection.into_draft(record_index),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesignVertexResolution {
    pub state_id: i64,
    vertex_slot: i64,
}

impl DesignVertexResolution {
    pub fn new(state_id: i64, vertex_slot: i64) -> Option<Self> {
        (vertex_slot >= 0).then_some(Self {
            state_id,
            vertex_slot,
        })
    }

    pub fn vertex_slot(self) -> i64 {
        self.vertex_slot
    }
}

/// Exact persistent `vertex_recipe_data` envelope.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DesignVertexRecipeWire")]
pub struct DesignVertexRecipe {
    frame: crate::records::frame_chain::RecordFrameChain,
    /// Source per-file dynamic primary class tag.
    pub class_tag: DesignClassTag,
    /// Byte offset of the same-index paired header.
    paired_byte_offset: u64,
    /// Source per-file dynamic paired class tag.
    paired_class_tag: DesignClassTag,
    /// Byte offset of the vertex-recipe record header.
    recipe_record_byte_offset: u64,
    /// Native construction-recipe arena id.
    pub recipe_id: String,
    /// Complete prefix before the length-prefixed recipe-family name.
    pub recipe_prefix_bytes: NativeBytes<Vec<u8>>,
    /// Persistent selector/reference entries decoded from the prefix.
    pub recipe_references: Vec<DesignRecipeReference>,
    /// Byte offset of the first post-name i32.
    pub recipe_program_offset: u64,
    /// Complete post-name i32 program.
    pub recipe_program: Vec<i32>,
    /// Historical state and proven stable vertex slot.
    pub resolution: Option<DesignVertexResolution>,
    /// Byte offset of the indexed record closing the envelope.
    next_byte_offset: u64,
}

impl DesignVertexRecipe {
    pub fn try_new(draft: DesignVertexRecipeDraft) -> Result<Self, String> {
        if !(draft.byte_offset < draft.paired_byte_offset
            && draft.paired_byte_offset < draft.recipe_record_byte_offset
            && draft.recipe_record_byte_offset < draft.next_byte_offset)
        {
            return Err(
                "paired_byte_offset/recipe_record_byte_offset/next_byte_offset must increase"
                    .into(),
            );
        }
        draft
            .recipe_record_byte_offset
            .checked_add(11)
            .ok_or("recipe_prefix_offset overflows")?;
        let frame = crate::records::frame_chain::RecordFrameChain::try_new(
            draft.record_index,
            draft.byte_offset,
            5,
            0,
        )?;
        let value = Self {
            frame,
            class_tag: draft.class_tag,
            paired_byte_offset: draft.paired_byte_offset,
            paired_class_tag: draft.paired_class_tag,
            recipe_record_byte_offset: draft.recipe_record_byte_offset,
            recipe_id: draft.recipe_id,
            recipe_prefix_bytes: (draft.recipe_prefix_bytes).into(),
            recipe_references: draft.recipe_references,
            recipe_program_offset: draft.recipe_program_offset,
            recipe_program: draft.recipe_program,
            resolution: draft.resolution,
            next_byte_offset: draft.next_byte_offset,
        };
        if value.recipe_record_index() != draft.recipe_record_index {
            return Err("recipe_record_index disagrees with frame layout".into());
        }
        if value.recipe_prefix_offset() != draft.recipe_prefix_offset {
            return Err("recipe_prefix_offset disagrees with frame layout".into());
        }
        if value.next_record_index() != draft.next_record_index {
            return Err("next_record_index disagrees with frame layout".into());
        }
        Ok(value)
    }
    pub fn into_draft(self) -> DesignVertexRecipeDraft {
        let record_index = self.record_index();
        let byte_offset = self.byte_offset();
        let recipe_record_index = self.recipe_record_index();
        let recipe_prefix_offset = self.recipe_prefix_offset();
        let next_record_index = self.next_record_index();
        DesignVertexRecipeDraft {
            record_index,
            byte_offset,
            class_tag: self.class_tag,
            paired_byte_offset: self.paired_byte_offset,
            paired_class_tag: self.paired_class_tag,
            recipe_record_index,
            recipe_record_byte_offset: self.recipe_record_byte_offset,
            recipe_id: self.recipe_id,
            recipe_prefix_offset,
            recipe_prefix_bytes: self.recipe_prefix_bytes.into_inner(),
            recipe_references: self.recipe_references,
            recipe_program_offset: self.recipe_program_offset,
            recipe_program: self.recipe_program,
            resolution: self.resolution,
            next_record_index,
            next_byte_offset: self.next_byte_offset,
        }
    }
    pub fn record_index(&self) -> u32 {
        self.frame.index(0)
    }
    pub fn byte_offset(&self) -> u64 {
        self.frame.offset(0)
    }
    pub fn recipe_record_index(&self) -> u32 {
        self.frame.index(3)
    }
    pub fn recipe_record_byte_offset(&self) -> u64 {
        self.recipe_record_byte_offset
    }
    pub fn recipe_prefix_offset(&self) -> u64 {
        self.recipe_record_byte_offset + 11
    }
    pub fn next_record_index(&self) -> u32 {
        self.frame.index(5)
    }
    pub fn next_byte_offset(&self) -> u64 {
        self.next_byte_offset
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DesignVertexRecipeDraft {
    pub record_index: u32,
    pub byte_offset: u64,
    pub class_tag: DesignClassTag,
    pub paired_byte_offset: u64,
    pub paired_class_tag: DesignClassTag,
    pub recipe_record_index: u32,
    pub recipe_record_byte_offset: u64,
    pub recipe_id: String,
    pub recipe_prefix_offset: u64,
    pub recipe_prefix_bytes: Vec<u8>,
    pub recipe_references: Vec<DesignRecipeReference>,
    pub recipe_program_offset: u64,
    pub recipe_program: Vec<i32>,
    pub resolution: Option<DesignVertexResolution>,
    pub next_record_index: u32,
    pub next_byte_offset: u64,
}

#[derive(Serialize, Deserialize)]
struct DesignVertexRecipeWire {
    /// Indexed record that owns the vertex-recipe envelope.
    record_index: u32,
    /// Byte offset of the owning indexed-record header.
    byte_offset: u64,
    /// Source per-file dynamic primary class tag.
    class_tag: String,
    /// Byte offset of the same-index paired header.
    paired_byte_offset: u64,
    /// Source per-file dynamic paired class tag.
    paired_class_tag: String,
    /// Indexed record containing the vertex recipe.
    recipe_record_index: u32,
    /// Byte offset of the vertex-recipe record header.
    recipe_record_byte_offset: u64,
    /// Native construction-recipe arena id.
    recipe_id: String,
    /// Byte offset of the recipe-specific prefix after the indexed header.
    recipe_prefix_offset: u64,
    /// Complete prefix before the length-prefixed recipe-family name.
    recipe_prefix_bytes: NativeBytes<Vec<u8>>,
    /// Persistent selector/reference entries decoded from the prefix.
    recipe_references: Vec<DesignRecipeReference>,
    /// Byte offset of the first post-name i32.
    recipe_program_offset: u64,
    /// Complete post-name i32 program.
    recipe_program: Vec<i32>,
    /// Historical topology state against which the vertex recipe was evaluated.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_recipe_state_id"
    )]
    recipe_state_id: Option<i64>,
    /// Stable vertex slot proven by the persistent face references and solved point.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_resolved_vertex_slot"
    )]
    resolved_vertex_slot: Option<i64>,
    /// Identity of the indexed record closing the envelope.
    next_record_index: u32,
    /// Byte offset of the indexed record closing the envelope.
    next_byte_offset: u64,
}

impl From<DesignVertexRecipe> for DesignVertexRecipeWire {
    fn from(value: DesignVertexRecipe) -> Self {
        let value = value.into_draft();
        Self {
            record_index: value.record_index,
            byte_offset: value.byte_offset,
            class_tag: value.class_tag.into(),
            paired_byte_offset: value.paired_byte_offset,
            paired_class_tag: value.paired_class_tag.into(),
            recipe_record_index: value.recipe_record_index,
            recipe_record_byte_offset: value.recipe_record_byte_offset,
            recipe_id: value.recipe_id,
            recipe_prefix_offset: value.recipe_prefix_offset,
            recipe_prefix_bytes: (value.recipe_prefix_bytes).into(),
            recipe_references: value.recipe_references,
            recipe_program_offset: value.recipe_program_offset,
            recipe_program: value.recipe_program,
            next_record_index: value.next_record_index,
            next_byte_offset: value.next_byte_offset,
            recipe_state_id: value.resolution.map(|resolution| resolution.state_id),
            resolved_vertex_slot: value.resolution.map(DesignVertexResolution::vertex_slot),
        }
    }
}

impl TryFrom<DesignVertexRecipeWire> for DesignVertexRecipe {
    type Error = String;

    fn try_from(value: DesignVertexRecipeWire) -> Result<Self, Self::Error> {
        let resolution = match (value.recipe_state_id, value.resolved_vertex_slot) {
            (None, None) => None,
            (Some(state_id), Some(vertex_slot)) => Some(
                DesignVertexResolution::new(state_id, vertex_slot)
                    .ok_or("resolved_vertex_slot must be nonnegative")?,
            ),
            _ => {
                return Err(
                    "recipe_state_id and resolved_vertex_slot must be present together".into(),
                );
            }
        };
        Self::try_new(DesignVertexRecipeDraft {
            record_index: value.record_index,
            byte_offset: value.byte_offset,
            class_tag: value.class_tag.try_into()?,
            paired_byte_offset: value.paired_byte_offset,
            paired_class_tag: value.paired_class_tag.try_into()?,
            recipe_record_index: value.recipe_record_index,
            recipe_record_byte_offset: value.recipe_record_byte_offset,
            recipe_id: value.recipe_id,
            recipe_prefix_offset: value.recipe_prefix_offset,
            recipe_prefix_bytes: value.recipe_prefix_bytes.into_inner(),
            recipe_references: value.recipe_references,
            recipe_program_offset: value.recipe_program_offset,
            recipe_program: value.recipe_program,
            next_record_index: value.next_record_index,
            next_byte_offset: value.next_byte_offset,
            resolution,
        })
    }
}

/// Corner-vertex recipe carried as one member of an edge-treatment group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignEdgeTreatmentVertexOperand {
    /// Globally unique deterministic identifier for this group member.
    pub id: String,
    /// Owning edge-treatment scope record.
    pub scope_record_index: u32,
    /// Zero-based position in the scope reference table.
    pub scope_reference_ordinal: u32,
    /// Owning counted construction group.
    pub group_record_index: u32,
    /// Zero-based position in the group's member run.
    pub group_member_ordinal: u32,
    /// Exact persistent vertex-recipe envelope and resolved historical corner.
    pub recipe: DesignVertexRecipe,
}

/// Plane through three persistent B-rep vertices.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DesignWorkPlaneConstructionWire")]
pub struct DesignWorkPlaneConstruction {
    /// Solved placement-frame record named by the scope.
    pub placement_record_index: u32,
    /// Persistent vertex inputs in source order.
    inputs: Box<[DesignVertexRecipe; 3]>,
}

impl DesignWorkPlaneConstruction {
    pub fn try_new(
        placement_record_index: u32,
        inputs: Box<[DesignVertexRecipe; 3]>,
    ) -> Result<Self, String> {
        validate_three_point_resolutions(inputs.each_ref().map(|input| input.resolution))?;
        Ok(Self {
            placement_record_index,
            inputs,
        })
    }

    pub fn inputs(&self) -> &[DesignVertexRecipe; 3] {
        &self.inputs
    }

    pub fn recipe_references_mut(&mut self) -> impl Iterator<Item = &mut DesignRecipeReference> {
        self.inputs
            .iter_mut()
            .flat_map(|recipe| recipe.recipe_references.iter_mut())
    }

    pub fn clear_resolution(&mut self) {
        for input in self.inputs.iter_mut() {
            input.resolution = None;
        }
    }

    pub fn try_set_resolution(
        &mut self,
        resolution: [DesignVertexResolution; 3],
    ) -> Result<(), String> {
        validate_three_point_resolutions(resolution.map(Some))?;
        for (input, resolution) in self.inputs.iter_mut().zip(resolution) {
            input.resolution = Some(resolution);
        }
        Ok(())
    }
}

fn validate_three_point_resolutions(
    resolutions: [Option<DesignVertexResolution>; 3],
) -> Result<(), String> {
    match resolutions {
        [None, None, None] => Ok(()),
        [Some(first), Some(second), Some(third)] => {
            if first.state_id != second.state_id || first.state_id != third.state_id {
                return Err("recipe_state_id must match across all three inputs".into());
            }
            if first.vertex_slot() == second.vertex_slot()
                || first.vertex_slot() == third.vertex_slot()
                || second.vertex_slot() == third.vertex_slot()
            {
                return Err("resolved_vertex_slot must be distinct across all three inputs".into());
            }
            Ok(())
        }
        _ => Err(
            "inputs resolution must be absent for all three vertices or present for all three"
                .into(),
        ),
    }
}

/// Wire form of [`DesignWorkPlaneConstruction`].
///
/// The single variant is deliberate. It stamps `"kind": "three_point"` into
/// the native JSON, keeping room for the other `WorkPlane` constructions
/// Fusion authors, and — unlike an internally tagged struct, which ignores
/// the tag field — it rejects any other `kind` on deserialization.
#[derive(Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum DesignWorkPlaneConstructionWire {
    ThreePoint {
        placement_record_index: u32,
        inputs: Box<[DesignVertexRecipe; 3]>,
    },
}

impl From<DesignWorkPlaneConstruction> for DesignWorkPlaneConstructionWire {
    fn from(value: DesignWorkPlaneConstruction) -> Self {
        Self::ThreePoint {
            placement_record_index: value.placement_record_index,
            inputs: value.inputs,
        }
    }
}

impl TryFrom<DesignWorkPlaneConstructionWire> for DesignWorkPlaneConstruction {
    type Error = String;
    fn try_from(value: DesignWorkPlaneConstructionWire) -> Result<Self, Self::Error> {
        let DesignWorkPlaneConstructionWire::ThreePoint {
            placement_record_index,
            inputs,
        } = value;
        Self::try_new(placement_record_index, inputs)
    }
}

fn validate_selection_offsets(
    [asset_id_offset, context_id_offset, identity_record_offset]: [u64; 3],
    identity_len: u64,
) -> Result<(), String> {
    identity_record_offset
        .checked_add(identity_len)
        .ok_or("identity_record_offset overflows")?;
    if !(asset_id_offset < context_id_offset && context_id_offset < identity_record_offset) {
        return Err(
            "asset_id_offset/context_id_offset/identity_record_offset must increase".into(),
        );
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignWorkPointPlaneSelection {
    pub class_tag: DesignClassTag,
    asset_id: DesignRelaxedGuidText,
    asset_id_offset: u64,
    context_id: DesignRelaxedGuidText,
    context_id_offset: u64,
    serialization_form: SelectionSerializationForm,
    identity_record_offset: u64,
    /// Serialized primary identity that names the `WorkPlane` scope.
    pub primary_identity: u64,
    pub work_plane_scope_record_index: u32,
}

impl DesignWorkPointPlaneSelection {
    pub fn try_new(
        record_index: u32,
        draft: DesignWorkPointPlaneSelectionDraft,
    ) -> Result<Self, String> {
        if record_index.checked_add(3) != Some(draft.identity_record_index) {
            return Err("carrier.identity_record_index must follow record_index by 3".into());
        }
        if record_index.checked_add(4) != Some(draft.next_record_index) {
            return Err("carrier.next_record_index must follow record_index by 4".into());
        }
        validate_selection_offsets(
            [
                draft.asset_id_offset,
                draft.context_id_offset,
                draft.identity_record_offset,
            ],
            29,
        )?;
        let value = Self {
            class_tag: draft.class_tag,
            asset_id: draft.asset_id,
            asset_id_offset: draft.asset_id_offset,
            context_id: draft.context_id,
            context_id_offset: draft.context_id_offset,
            serialization_form: draft.serialization_form,
            identity_record_offset: draft.identity_record_offset,
            primary_identity: draft.primary_identity,
            work_plane_scope_record_index: draft.work_plane_scope_record_index,
        };
        if value.next_byte_offset() != draft.next_byte_offset {
            return Err("next_byte_offset disagrees with frame layout".into());
        }
        if value.primary_identity_offset() != draft.primary_identity_offset {
            return Err("primary_identity_offset disagrees with frame layout".into());
        }
        Ok(value)
    }
    fn into_draft(self, record_index: u32) -> DesignWorkPointPlaneSelectionDraft {
        let next_byte_offset = self.next_byte_offset();
        let primary_identity_offset = self.primary_identity_offset();
        DesignWorkPointPlaneSelectionDraft {
            class_tag: self.class_tag,
            asset_id: self.asset_id,
            asset_id_offset: self.asset_id_offset,
            context_id: self.context_id,
            context_id_offset: self.context_id_offset,
            serialization_form: self.serialization_form,
            identity_record_index: record_index + 3,
            identity_record_offset: self.identity_record_offset,
            primary_identity: self.primary_identity,
            primary_identity_offset,
            work_plane_scope_record_index: self.work_plane_scope_record_index,
            next_record_index: record_index + 4,
            next_byte_offset,
        }
    }
    pub fn asset_id_offset(&self) -> u64 {
        self.asset_id_offset
    }
    fn primary_identity_offset(&self) -> u64 {
        self.identity_record_offset + 21
    }
    fn next_byte_offset(&self) -> u64 {
        self.identity_record_offset + 29
    }
}

/// Unadmitted `DesignWorkPointPlaneSelection` fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignWorkPointPlaneSelectionDraft {
    /// Source per-file dynamic primary class tag.
    pub class_tag: DesignClassTag,
    /// Asset UUID qualifying the selection namespace.
    pub asset_id: DesignRelaxedGuidText,
    /// Byte offset of the asset identifier's UTF-16LE code units.
    pub asset_id_offset: u64,
    /// UUID of the selection context.
    pub context_id: DesignRelaxedGuidText,
    /// Byte offset of the context UUID's UTF-16LE code units.
    pub context_id_offset: u64,
    #[serde(default, skip_serializing_if = "crate::history_records::is_default")]
    pub serialization_form: SelectionSerializationForm,
    /// Nested indexed record carrying the persistent identity.
    pub identity_record_index: u32,
    /// Byte offset of the nested identity record.
    pub identity_record_offset: u64,
    /// Serialized primary identity immediately preceding the `WorkPlane` scope.
    pub primary_identity: u64,
    /// Byte offset of the primary identity.
    pub primary_identity_offset: u64,
    /// Selected `WorkPlane` scope record index.
    pub work_plane_scope_record_index: u32,
    /// Identity of the indexed record closing the selection envelope.
    pub next_record_index: u32,
    /// Byte offset of the indexed record closing the selection envelope.
    pub next_byte_offset: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignWorkPointOriginPlaneSelection {
    pub class_tag: DesignClassTag,
    asset_id: DesignRelaxedGuidText,
    asset_id_offset: u64,
    context_id: DesignRelaxedGuidText,
    context_id_offset: u64,
    serialization_form: SelectionSerializationForm,
    identity_record_offset: u64,
    pub primary_identity: u64,
    pub plane: u8,
}

impl DesignWorkPointOriginPlaneSelection {
    pub fn try_new(
        record_index: u32,
        draft: DesignWorkPointOriginPlaneSelectionDraft,
    ) -> Result<Self, String> {
        if record_index.checked_add(3) != Some(draft.identity_record_index) {
            return Err("carrier.identity_record_index must follow record_index by 3".into());
        }
        if record_index.checked_add(4) != Some(draft.next_record_index) {
            return Err("carrier.next_record_index must follow record_index by 4".into());
        }
        if draft.plane > 2 {
            return Err("carrier.plane must be 0 (XY), 1 (XZ), or 2 (YZ)".into());
        }
        validate_selection_offsets(
            [
                draft.asset_id_offset,
                draft.context_id_offset,
                draft.identity_record_offset,
            ],
            29,
        )?;
        let value = Self {
            class_tag: draft.class_tag,
            asset_id: draft.asset_id,
            asset_id_offset: draft.asset_id_offset,
            context_id: draft.context_id,
            context_id_offset: draft.context_id_offset,
            serialization_form: draft.serialization_form,
            identity_record_offset: draft.identity_record_offset,
            primary_identity: draft.primary_identity,
            plane: draft.plane,
        };
        if value.next_byte_offset() != draft.next_byte_offset {
            return Err("next_byte_offset disagrees with frame layout".into());
        }
        if value.primary_identity_offset() != draft.primary_identity_offset {
            return Err("primary_identity_offset disagrees with frame layout".into());
        }
        Ok(value)
    }
    fn into_draft(self, record_index: u32) -> DesignWorkPointOriginPlaneSelectionDraft {
        let next_byte_offset = self.next_byte_offset();
        let primary_identity_offset = self.primary_identity_offset();
        DesignWorkPointOriginPlaneSelectionDraft {
            class_tag: self.class_tag,
            asset_id: self.asset_id,
            asset_id_offset: self.asset_id_offset,
            context_id: self.context_id,
            context_id_offset: self.context_id_offset,
            serialization_form: self.serialization_form,
            identity_record_index: record_index + 3,
            identity_record_offset: self.identity_record_offset,
            primary_identity: self.primary_identity,
            primary_identity_offset,
            plane: self.plane,
            next_record_index: record_index + 4,
            next_byte_offset,
        }
    }
    pub fn asset_id(&self) -> &DesignRelaxedGuidText {
        &self.asset_id
    }
    pub fn asset_id_offset(&self) -> u64 {
        self.asset_id_offset
    }
    pub fn context_id(&self) -> &DesignRelaxedGuidText {
        &self.context_id
    }
    pub fn context_id_offset(&self) -> u64 {
        self.context_id_offset
    }
    pub fn identity_record_offset(&self) -> u64 {
        self.identity_record_offset
    }
    pub fn primary_identity_offset(&self) -> u64 {
        self.identity_record_offset + 21
    }
    pub fn next_byte_offset(&self) -> u64 {
        self.identity_record_offset + 29
    }
}

/// Unadmitted `DesignWorkPointOriginPlaneSelection` fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignWorkPointOriginPlaneSelectionDraft {
    /// Source per-file dynamic primary class tag.
    pub class_tag: DesignClassTag,
    /// Asset UUID qualifying the selection namespace.
    pub asset_id: DesignRelaxedGuidText,
    /// Byte offset of the asset identifier's UTF-16LE code units.
    pub asset_id_offset: u64,
    /// UUID of the selection context.
    pub context_id: DesignRelaxedGuidText,
    /// Byte offset of the context UUID's UTF-16LE code units.
    pub context_id_offset: u64,
    #[serde(default, skip_serializing_if = "crate::history_records::is_default")]
    pub serialization_form: SelectionSerializationForm,
    /// Nested indexed record carrying the persistent identity.
    pub identity_record_index: u32,
    /// Byte offset of the nested identity record.
    pub identity_record_offset: u64,
    /// Serialized primary identity naming the origin plane.
    pub primary_identity: u64,
    /// Byte offset of the primary identity.
    pub primary_identity_offset: u64,
    /// Origin plane ordinal (`0` XY, `1` XZ, `2` YZ).
    pub plane: u8,
    /// Identity of the indexed record closing the selection envelope.
    pub next_record_index: u32,
    /// Byte offset of the indexed record closing the selection envelope.
    pub next_byte_offset: u64,
}

/// Identity record layout of a direct sketch-point selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignWorkPointSketchPointIdentityForm {
    /// 41-byte record with a presence byte and marked `u32` slots.
    #[default]
    Marked,
    /// 37-byte record with two `u64` slots.
    Compact,
}

impl DesignWorkPointSketchPointIdentityForm {
    pub fn sketch_record_index_offset(self) -> usize {
        match self {
            Self::Marked => crate::layout::work_point_sketch_point_identity::SKETCH_RECORD_INDEX,
            Self::Compact => {
                crate::layout::work_point_sketch_point_compact_identity::SKETCH_RECORD_INDEX
            }
        }
    }

    pub fn point_persistent_id_offset(self) -> usize {
        match self {
            Self::Marked => crate::layout::work_point_sketch_point_identity::POINT_PERSISTENT_ID,
            Self::Compact => {
                crate::layout::work_point_sketch_point_compact_identity::POINT_PERSISTENT_ID
            }
        }
    }

    pub fn len(self) -> usize {
        match self {
            Self::Marked => crate::layout::work_point_sketch_point_identity::LEN,
            Self::Compact => crate::layout::work_point_sketch_point_compact_identity::LEN,
        }
    }

    pub fn is_empty(self) -> bool {
        self.len() == 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignWorkPointSketchPointSelection {
    pub class_tag: DesignClassTag,
    asset_id: DesignRelaxedGuidText,
    asset_id_offset: u64,
    context_id: DesignRelaxedGuidText,
    context_id_offset: u64,
    serialization_form: SelectionSerializationForm,
    identity_record_offset: u64,
    identity_form: DesignWorkPointSketchPointIdentityForm,
    pub sketch_record_index: u32,
    pub point_persistent_id: u64,
    pub point_native_id: String,
}

impl DesignWorkPointSketchPointSelection {
    pub fn try_new(
        record_index: u32,
        draft: DesignWorkPointSketchPointSelectionDraft,
    ) -> Result<Self, String> {
        if record_index.checked_add(3) != Some(draft.identity_record_index)
            || record_index.checked_add(4) != Some(draft.next_record_index)
        {
            return Err("carrier identity/next_record_index disagree with input frame".into());
        }
        validate_selection_offsets(
            [
                draft.asset_id_offset,
                draft.context_id_offset,
                draft.identity_record_offset,
            ],
            u64_from_index(draft.identity_form.len()),
        )?;
        let value = Self {
            class_tag: draft.class_tag,
            asset_id: draft.asset_id,
            asset_id_offset: draft.asset_id_offset,
            context_id: draft.context_id,
            context_id_offset: draft.context_id_offset,
            serialization_form: draft.serialization_form,
            identity_record_offset: draft.identity_record_offset,
            identity_form: draft.identity_form,
            sketch_record_index: draft.sketch_record_index,
            point_persistent_id: draft.point_persistent_id,
            point_native_id: draft.point_native_id,
        };
        if value.next_byte_offset() != draft.next_byte_offset {
            return Err("next_byte_offset disagrees with frame layout".into());
        }
        if value.sketch_record_index_offset() != draft.sketch_record_index_offset {
            return Err("sketch_record_index_offset disagrees with frame layout".into());
        }
        if value.point_persistent_id_offset() != draft.point_persistent_id_offset {
            return Err("point_persistent_id_offset disagrees with frame layout".into());
        }
        Ok(value)
    }
    fn into_draft(self, record_index: u32) -> DesignWorkPointSketchPointSelectionDraft {
        let next_byte_offset = self.next_byte_offset();
        let sketch_record_index_offset = self.sketch_record_index_offset();
        let point_persistent_id_offset = self.point_persistent_id_offset();
        DesignWorkPointSketchPointSelectionDraft {
            class_tag: self.class_tag,
            asset_id: self.asset_id,
            asset_id_offset: self.asset_id_offset,
            context_id: self.context_id,
            context_id_offset: self.context_id_offset,
            serialization_form: self.serialization_form,
            identity_record_index: record_index + 3,
            identity_record_offset: self.identity_record_offset,
            identity_form: self.identity_form,
            sketch_record_index: self.sketch_record_index,
            sketch_record_index_offset,
            point_persistent_id: self.point_persistent_id,
            point_persistent_id_offset,
            point_native_id: self.point_native_id,
            next_record_index: record_index + 4,
            next_byte_offset,
        }
    }
    pub fn asset_id_offset(&self) -> u64 {
        self.asset_id_offset
    }
    fn sketch_record_index_offset(&self) -> u64 {
        self.identity_record_offset
            + u64_from_index(self.identity_form.sketch_record_index_offset())
    }
    fn point_persistent_id_offset(&self) -> u64 {
        self.identity_record_offset
            + u64_from_index(self.identity_form.point_persistent_id_offset())
    }
    fn next_byte_offset(&self) -> u64 {
        self.identity_record_offset + u64_from_index(self.identity_form.len())
    }
}

/// Unadmitted `DesignWorkPointSketchPointSelection` fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignWorkPointSketchPointSelectionDraft {
    /// Source per-file dynamic primary class tag.
    pub class_tag: DesignClassTag,
    /// Asset UUID qualifying the selection namespace.
    pub asset_id: DesignRelaxedGuidText,
    /// Byte offset of the asset identifier's UTF-16LE code units.
    pub asset_id_offset: u64,
    /// UUID of the selection context.
    pub context_id: DesignRelaxedGuidText,
    /// Byte offset of the context UUID's UTF-16LE code units.
    pub context_id_offset: u64,
    #[serde(default, skip_serializing_if = "crate::history_records::is_default")]
    pub serialization_form: SelectionSerializationForm,
    /// Nested indexed record carrying the persistent identity.
    pub identity_record_index: u32,
    /// Byte offset of the nested identity record.
    pub identity_record_offset: u64,
    /// Layout of the nested identity record.
    #[serde(default, skip_serializing_if = "crate::history_records::is_default")]
    pub identity_form: DesignWorkPointSketchPointIdentityForm,
    /// Record identity of the owning Sketch entity.
    pub sketch_record_index: u32,
    /// Byte offset of the Sketch entity identity.
    pub sketch_record_index_offset: u64,
    /// Persistent identity of the selected sketch point.
    pub point_persistent_id: u64,
    /// Byte offset of the sketch-point identity.
    pub point_persistent_id_offset: u64,
    /// Native id of the decoded sketch-point record selected by this frame.
    pub point_native_id: String,
    /// Identity of the indexed record closing the selection envelope.
    pub next_record_index: u32,
    /// Byte offset of the indexed record closing the selection envelope.
    pub next_byte_offset: u64,
}

/// Construction rule whose input arity and decoded carrier roles agree.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DesignWorkPointRuleForm")]
pub struct DesignWorkPointRule {
    form: DesignWorkPointRuleForm,
}

impl Serialize for DesignWorkPointRule {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.form.serialize(serializer)
    }
}

impl DesignWorkPointRule {
    pub fn from_serialized(
        reference_type: u32,
        inputs: Vec<DesignWorkPointInput>,
    ) -> Result<Self, String> {
        let form = match (reference_type, inputs.len()) {
            (5, 1) => DesignWorkPointRuleForm::CircleCenter {
                input: take_one_work_point_input(inputs)?,
            },
            (7, 2) => DesignWorkPointRuleForm::TwoEdgeIntersection {
                inputs: take_work_point_inputs(inputs)?,
            },
            (8, 3) => DesignWorkPointRuleForm::ThreePlaneIntersection {
                inputs: take_work_point_inputs(inputs)?,
            },
            (10, 1) => DesignWorkPointRuleForm::Vertex {
                input: take_one_work_point_input(inputs)?,
            },
            (14, 2) => DesignWorkPointRuleForm::EdgePlaneIntersection {
                inputs: take_work_point_inputs(inputs)?,
            },
            (20, 1) => DesignWorkPointRuleForm::DistanceOnEdge {
                input: take_one_work_point_input(inputs)?,
            },
            _ => DesignWorkPointRuleForm::Native {
                reference_type,
                inputs,
            },
        };
        let is_edge = |input: &DesignWorkPointInput| {
            input.carrier.as_deref().is_none_or(|carrier| {
                matches!(carrier, DesignWorkPointInputCarrier::EdgeRecipe { .. })
            })
        };
        let is_vertex = |input: &DesignWorkPointInput| {
            input.carrier.as_deref().is_none_or(|carrier| {
                matches!(
                    carrier,
                    DesignWorkPointInputCarrier::VertexRecipe { .. }
                        | DesignWorkPointInputCarrier::SketchPoint { .. }
                )
            })
        };
        let is_plane = |input: &DesignWorkPointInput| {
            input.carrier.as_deref().is_none_or(|carrier| {
                matches!(
                    carrier,
                    DesignWorkPointInputCarrier::WorkPlane { .. }
                        | DesignWorkPointInputCarrier::OriginPlane { .. }
                )
            })
        };
        let compatible = match &form {
            DesignWorkPointRuleForm::CircleCenter { input }
            | DesignWorkPointRuleForm::DistanceOnEdge { input } => is_edge(input),
            DesignWorkPointRuleForm::TwoEdgeIntersection { inputs } => inputs.iter().all(is_edge),
            DesignWorkPointRuleForm::ThreePlaneIntersection { inputs } => {
                inputs.iter().all(is_plane)
            }
            DesignWorkPointRuleForm::Vertex { input } => is_vertex(input),
            DesignWorkPointRuleForm::EdgePlaneIntersection { inputs } => {
                is_edge(&inputs[0]) && is_plane(&inputs[1])
            }
            DesignWorkPointRuleForm::Native { .. } => true,
        };
        if !compatible {
            return Err(
                "WorkPoint rule input carrier conflicts with its reference_type role".into(),
            );
        }
        Ok(Self { form })
    }

    pub fn form(&self) -> &DesignWorkPointRuleForm {
        &self.form
    }

    pub fn reference_type(&self) -> u32 {
        self.form.reference_type()
    }

    pub fn inputs(&self) -> &[DesignWorkPointInput] {
        self.form.inputs()
    }

    pub fn vertex_recipes_mut(&mut self) -> impl Iterator<Item = &mut DesignVertexRecipe> {
        let inputs = match &mut self.form {
            DesignWorkPointRuleForm::Vertex { input } => std::slice::from_mut(input),
            DesignWorkPointRuleForm::Native { inputs, .. } => inputs.as_mut_slice(),
            _ => &mut [],
        };
        inputs
            .iter_mut()
            .filter_map(|input| match input.carrier.as_deref_mut()? {
                DesignWorkPointInputCarrier::VertexRecipe { recipe } => Some(recipe),
                _ => None,
            })
    }
}

fn take_work_point_inputs<const N: usize>(
    inputs: Vec<DesignWorkPointInput>,
) -> Result<[DesignWorkPointInput; N], String> {
    inputs
        .try_into()
        .map_err(|_| "WorkPoint input arity changed during admission".into())
}

fn take_one_work_point_input(
    inputs: Vec<DesignWorkPointInput>,
) -> Result<DesignWorkPointInput, String> {
    let [input] = take_work_point_inputs(inputs)?;
    Ok(input)
}

impl TryFrom<DesignWorkPointRuleForm> for DesignWorkPointRule {
    type Error = String;

    fn try_from(value: DesignWorkPointRuleForm) -> Result<Self, Self::Error> {
        let canonical = Self::from_serialized(value.reference_type(), value.inputs().to_vec())?;
        if std::mem::discriminant(&value) != std::mem::discriminant(canonical.form()) {
            return Err(
                "WorkPoint native rule reference_type and input arity identify a supported rule"
                    .into(),
            );
        }
        Ok(canonical)
    }
}

/// Construction rule and exact input arity carried by a `WorkPoint` point-data record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DesignWorkPointRuleForm {
    /// Center of one selected circular edge.
    CircleCenter {
        /// Selected circular-edge carrier.
        input: DesignWorkPointInput,
    },
    /// Intersection of two selected edges.
    TwoEdgeIntersection {
        /// Selected edge carriers in source order.
        inputs: [DesignWorkPointInput; 2],
    },
    /// Intersection of three selected planes.
    ThreePlaneIntersection {
        /// Selected plane carriers in source order.
        inputs: [DesignWorkPointInput; 3],
    },
    /// One selected B-rep vertex.
    Vertex {
        /// Selected vertex carrier.
        input: DesignWorkPointInput,
    },
    /// Intersection of one selected edge and one selected plane, in source order.
    EdgePlaneIntersection {
        /// Edge and plane carriers in serialized order.
        inputs: [DesignWorkPointInput; 2],
    },
    /// Point at a specified distance along one selected edge.
    DistanceOnEdge {
        /// Selected edge carrier.
        input: DesignWorkPointInput,
    },
    /// Source rule code and inputs retained without a normalized rule variant.
    Native {
        /// Serialized `refType` value.
        reference_type: u32,
        /// Counted input-reference run in source order.
        inputs: Vec<DesignWorkPointInput>,
    },
}

impl DesignWorkPointRuleForm {
    fn reference_type(&self) -> u32 {
        match self {
            Self::CircleCenter { .. } => 5,
            Self::TwoEdgeIntersection { .. } => 7,
            Self::ThreePlaneIntersection { .. } => 8,
            Self::Vertex { .. } => 10,
            Self::EdgePlaneIntersection { .. } => 14,
            Self::DistanceOnEdge { .. } => 20,
            Self::Native { reference_type, .. } => *reference_type,
        }
    }

    fn inputs(&self) -> &[DesignWorkPointInput] {
        match self {
            Self::CircleCenter { input }
            | Self::Vertex { input }
            | Self::DistanceOnEdge { input } => std::slice::from_ref(input),
            Self::TwoEdgeIntersection { inputs } | Self::EdgePlaneIntersection { inputs } => inputs,
            Self::ThreePlaneIntersection { inputs } => inputs,
            Self::Native { inputs, .. } => inputs,
        }
    }
}

/// Exact solved construction carried by a `WorkPoint` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignWorkPointConstruction {
    /// Point-data record selected by the scope.
    pub point_record_index: u32,
    /// Byte offset of the point-data record header.
    pub point_record_byte_offset: u64,
    /// Solved point in source model centimetres.
    pub position: [FiniteReal; 3],
    /// Byte offset of the first position coordinate.
    pub position_offset: u64,
    /// Typed construction rule and its source inputs.
    pub rule: DesignWorkPointRule,
    /// Byte offset of the serialized `refType` value.
    pub reference_type_offset: u64,
}

impl DesignWorkPointInput {
    pub fn try_set_carrier(
        &mut self,
        carrier: Option<Box<DesignWorkPointInputCarrier>>,
    ) -> Result<(), String> {
        *self = Self::try_new(self.record_index, self.reference_offset, carrier)?;
        Ok(())
    }
}

mod serialize;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_point_selection_round_trips_serialization_form_one() {
        let guid =
            |s: &str| DesignRelaxedGuidText::try_from(s.to_owned()).expect("valid relaxed guid");
        let class_tag: DesignClassTag = "311".to_owned().try_into().expect("valid class tag");
        let asset_id = guid("11111111-1111-1111-1111-111111111111");
        let context_id = guid("22222222-2222-2222-2222-222222222222");

        let origin = DesignWorkPointOriginPlaneSelection::try_new(
            10,
            DesignWorkPointOriginPlaneSelectionDraft {
                class_tag: class_tag.clone(),
                asset_id: asset_id.clone(),
                asset_id_offset: 100,
                context_id: context_id.clone(),
                context_id_offset: 200,
                serialization_form: SelectionSerializationForm::One,
                identity_record_index: 13,
                identity_record_offset: 300,
                primary_identity: 42,
                primary_identity_offset: 321,
                plane: 0,
                next_record_index: 14,
                next_byte_offset: 329,
            },
        )
        .unwrap();
        let plane = DesignWorkPointPlaneSelection::try_new(
            20,
            DesignWorkPointPlaneSelectionDraft {
                class_tag: class_tag.clone(),
                asset_id: asset_id.clone(),
                asset_id_offset: 100,
                context_id: context_id.clone(),
                context_id_offset: 200,
                serialization_form: SelectionSerializationForm::One,
                identity_record_index: 23,
                identity_record_offset: 300,
                primary_identity: 43,
                primary_identity_offset: 321,
                work_plane_scope_record_index: 5,
                next_record_index: 24,
                next_byte_offset: 329,
            },
        )
        .unwrap();
        let sketch_point = DesignWorkPointSketchPointSelection::try_new(
            30,
            DesignWorkPointSketchPointSelectionDraft {
                class_tag,
                asset_id,
                asset_id_offset: 100,
                context_id,
                context_id_offset: 200,
                serialization_form: SelectionSerializationForm::One,
                identity_record_index: 33,
                identity_record_offset: 300,
                identity_form: DesignWorkPointSketchPointIdentityForm::Compact,
                sketch_record_index: 7,
                sketch_record_index_offset: 300
                    + u64_from_index(
                        DesignWorkPointSketchPointIdentityForm::Compact
                            .sketch_record_index_offset(),
                    ),
                point_persistent_id: 99,
                point_persistent_id_offset: 300
                    + u64_from_index(
                        DesignWorkPointSketchPointIdentityForm::Compact
                            .point_persistent_id_offset(),
                    ),
                point_native_id: "f3d:Design/BulkStream.dat:sketch-point#99".into(),
                next_record_index: 34,
                next_byte_offset: 300
                    + u64_from_index(DesignWorkPointSketchPointIdentityForm::Compact.len()),
            },
        )
        .unwrap();

        for (record_index, carrier) in [
            (
                10,
                DesignWorkPointInputCarrier::OriginPlane { selection: origin },
            ),
            (
                20,
                DesignWorkPointInputCarrier::WorkPlane { selection: plane },
            ),
            (
                30,
                DesignWorkPointInputCarrier::SketchPoint {
                    selection: sketch_point,
                },
            ),
        ] {
            let input =
                DesignWorkPointInput::try_new(record_index, 50, Some(Box::new(carrier))).unwrap();
            let json = serde_json::to_value(&input).unwrap();
            assert_eq!(
                json["carrier"]["selection"]["serialization_form"],
                serde_json::json!(1),
                "serialization_form must be preserved for record_index {record_index}"
            );
            let round_tripped: DesignWorkPointInput = serde_json::from_value(json).unwrap();
            assert_eq!(round_tripped, input);
        }
    }
}
