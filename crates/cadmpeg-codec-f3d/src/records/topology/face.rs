// SPDX-License-Identifier: Apache-2.0
//! Face operands, face source groups and face recipe structures.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::body_recipe::DesignOperandGroup;
use super::construction::DesignConstructionPersistentIdentity;
use super::edge_recipe::DesignTopologyRecipeSide;
use super::historical_context::DesignHistoricalFaceSupportContext;
use super::sketch_profile::DesignSketchProfileOperand;
use crate::records::dimensions::DesignRecipeReference;
use crate::records::feature::hole::DesignPlacementFace;
use crate::records::identity::Located;
use crate::records::identity::NonEmptyByteSpan;
use crate::records::recipes::ConstructionRecipeKind;
use crate::records::references::DesignClassTag;
use crate::records::serde_column::SliceColumn;
use cadmpeg_ir::ids::FaceId;
use serde::Deserialize;
use serde::Serialize;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::hash::Hash;

cadmpeg_core::named_optional_field!(
    deserialize_placement_face,
    DesignPlacementFace,
    "placement_face"
);
cadmpeg_core::named_optional_field!(
    deserialize_recipe_face_bindings,
    Vec<i64>,
    "recipe_face_bindings"
);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct RegisteredFaceRecipeFrame {
    pub(crate) record_index: u32,
    pub(crate) primary_offset: u64,
    pub(crate) secondary_offset: u64,
    pub(crate) end_offset: u64,
    pub(crate) next_primary_index: Option<u64>,
}

/// Face-selection operand owned by a parameter scope.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(try_from = "DesignFaceOperandWire")]
pub(crate) struct DesignFaceOperand {
    frame: crate::records::frame_chain::RecordFrameChain,
    /// Distance from the primary record to the recipe record: `3` after a tail
    /// marker at record `N + 2`, `2` with a separate tail marker, and more when
    /// the recipe records of the adjacent faces stand before it.
    recipe_index_delta: u32,
    registered_recipe_frame: Option<RegisteredFaceRecipeFrame>,
    /// Globally unique deterministic identifier for this native operand.
    pub(crate) id: String,
    /// Owning parameter-scope record.
    pub(crate) scope_record_index: u32,
    /// Zero-based position in the scope's ordered reference table.
    pub(crate) scope_reference_ordinal: u32,
    /// Owning construction-operand group, absent for a direct scope operand.
    pub(crate) group: Option<DesignOperandGroup>,
    /// Source per-file dynamic three-digit ASCII primary class tag.
    pub(crate) class_tag: DesignClassTag,
    /// Byte offset of the same-index paired header.
    paired_byte_offset: u64,
    /// Source per-file dynamic three-digit ASCII paired class tag.
    paired_class_tag: DesignClassTag,
    /// Byte offset of the recipe record's indexed header.
    recipe_record_byte_offset: u64,
    /// Native construction-recipe arena id.
    pub(crate) recipe_id: String,
    /// Complete recipe-specific prefix before the length-prefixed family name.
    pub(crate) recipe_prefix_bytes: NativeBytes<Vec<u8>>,
    /// Persistent Design selector/reference entries decoded from the prefix.
    pub(crate) recipe_references: Vec<DesignRecipeReference>,
    /// Exact face-recipe family.
    pub(crate) recipe_kind: ConstructionRecipeKind,
    /// Byte offset of the first i32 after the framed recipe-family name.
    pub(crate) recipe_program_offset: u64,
    /// Complete post-name i32 program ending at the next indexed record.
    pub(crate) recipe_program: Vec<i32>,
    /// Ordered nodes partitioning the program after its three-word header.
    pub(crate) recipe_nodes: Vec<DesignFaceRecipeNode>,
    /// Decode-only diagnostic, omitted from the wire representation.
    pub(crate) recipe_search_exhaustions: u32,
    /// Active solved faces carrying the recipe's persistent Design reference.
    pub(crate) candidate_faces: Vec<FaceId>,
    /// Candidate faces not explicitly named as topology context by a prefix
    /// selector carrying the recipe's own Design reference.
    pub(crate) unreferenced_candidate_faces: Vec<FaceId>,
    /// Faces named by a prefix operand carrying the recipe's own token and
    /// Design reference under a different native selector.
    pub(crate) alternate_selector_candidate_faces: Vec<FaceId>,
    /// Further faces of bodies outside the current model that the recipe of a
    /// Work Plane or Work Axis without a bound history names.
    pub(crate) past_candidate_faces: Vec<FaceId>,
    /// Candidate faces present in the ASM topology immediately preceding the
    /// owning feature.
    pub(crate) preceding_candidate_faces: Vec<FaceId>,
    /// Preceding candidate faces deleted or updated by the owning feature's
    /// exact ASM state transition.
    pub(crate) changed_candidate_faces: Vec<FaceId>,
    /// Active candidates mapped through an invariant surface carrier to face
    /// owners in the immediately preceding historical topology.
    pub(crate) historical_support_contexts: Vec<DesignHistoricalFaceSupportContext>,
    /// Faces of the first recipe reference mapped through an invariant
    /// surface carrier to face owners in the immediately preceding historical
    /// topology.
    pub(crate) first_reference_support_contexts: Vec<DesignHistoricalFaceSupportContext>,
    /// Loop edges of the support-context boundaries of a Chamfer bounded-face
    /// operand whose two adjacent faces meet with tangent continuity.
    pub(crate) tangent_boundary_edge_slots: Vec<i64>,
    /// Loop edges of the support-context boundaries of a Chamfer bounded-face
    /// operand whose continuity the preceding topology does not determine.
    pub(crate) undetermined_continuity_edge_slots: Vec<i64>,
    /// Ordered stable historical face slots proven by the preceding topology
    /// or exact feature transition.
    pub(crate) resolved_face_slots: Vec<i64>,
    /// Current active-BREP face identity proven by a legacy Extrude recipe
    /// when no preceding historical slot exists.
    pub(crate) resolved_active_face: Option<FaceId>,
    /// Input face slot selected by the placement of a Hole without a recipe proof.
    pub(crate) placement_face: Option<DesignPlacementFace>,
    /// The preceding face slots whose complete boundaries the counted recipe
    /// of an Extrude start or termination binds, where it selects no face.
    pub(crate) recipe_face_bindings: Option<Vec<i64>>,
    /// Identity of the indexed record following the operand frame.
    pub(crate) next_record_index: u32,
    /// Byte offset of the indexed record following the operand frame.
    next_byte_offset: u64,
}

#[cfg(test)]
thread_local! {
    static FACE_OPERAND_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Clone for DesignFaceOperand {
    fn clone(&self) -> Self {
        #[cfg(test)]
        FACE_OPERAND_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        Self {
            frame: self.frame,
            recipe_index_delta: self.recipe_index_delta,
            registered_recipe_frame: self.registered_recipe_frame,
            id: self.id.clone(),
            scope_record_index: self.scope_record_index,
            scope_reference_ordinal: self.scope_reference_ordinal,
            group: self.group,
            class_tag: self.class_tag.clone(),
            paired_byte_offset: self.paired_byte_offset,
            paired_class_tag: self.paired_class_tag.clone(),
            recipe_record_byte_offset: self.recipe_record_byte_offset,
            recipe_id: self.recipe_id.clone(),
            recipe_prefix_bytes: (self.recipe_prefix_bytes.clone()),
            recipe_references: self.recipe_references.clone(),
            recipe_kind: self.recipe_kind,
            recipe_program_offset: self.recipe_program_offset,
            recipe_program: self.recipe_program.clone(),
            recipe_nodes: self.recipe_nodes.clone(),
            recipe_search_exhaustions: self.recipe_search_exhaustions,
            candidate_faces: self.candidate_faces.clone(),
            unreferenced_candidate_faces: self.unreferenced_candidate_faces.clone(),
            alternate_selector_candidate_faces: self.alternate_selector_candidate_faces.clone(),
            past_candidate_faces: self.past_candidate_faces.clone(),
            preceding_candidate_faces: self.preceding_candidate_faces.clone(),
            changed_candidate_faces: self.changed_candidate_faces.clone(),
            historical_support_contexts: self.historical_support_contexts.clone(),
            first_reference_support_contexts: self.first_reference_support_contexts.clone(),
            tangent_boundary_edge_slots: self.tangent_boundary_edge_slots.clone(),
            undetermined_continuity_edge_slots: self.undetermined_continuity_edge_slots.clone(),
            resolved_face_slots: self.resolved_face_slots.clone(),
            resolved_active_face: self.resolved_active_face.clone(),
            placement_face: self.placement_face,
            recipe_face_bindings: self.recipe_face_bindings.clone(),
            next_record_index: self.next_record_index,
            next_byte_offset: self.next_byte_offset,
        }
    }
}

impl Serialize for DesignFaceOperand {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct BorrowedWire<'a> {
            id: &'a str,
            scope_record_index: u32,
            scope_reference_ordinal: u32,
            #[serde(skip_serializing_if = "Option::is_none")]
            group_record_index: Option<u32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            group_member_ordinal: Option<u32>,
            record_index: u32,
            byte_offset: u64,
            class_tag: &'a str,
            paired_byte_offset: u64,
            paired_class_tag: &'a str,
            recipe_record_index: u32,
            recipe_record_byte_offset: u64,
            recipe_id: &'a str,
            recipe_prefix_offset: u64,
            recipe_prefix_bytes: NativeBytes<&'a [u8]>,
            recipe_references: &'a Vec<DesignRecipeReference>,
            recipe_kind: ConstructionRecipeKind,
            recipe_program_offset: u64,
            recipe_program: &'a Vec<i32>,
            recipe_node_offsets: SliceColumn<'a, DesignFaceRecipeNode, u64>,
            recipe_nodes: &'a Vec<DesignFaceRecipeNode>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            candidate_faces: &'a Vec<FaceId>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            unreferenced_candidate_faces: &'a Vec<FaceId>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            alternate_selector_candidate_faces: &'a Vec<FaceId>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            past_candidate_faces: &'a Vec<FaceId>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            preceding_candidate_faces: &'a Vec<FaceId>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            changed_candidate_faces: &'a Vec<FaceId>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            historical_support_contexts: &'a Vec<DesignHistoricalFaceSupportContext>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            first_reference_support_contexts: &'a Vec<DesignHistoricalFaceSupportContext>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            tangent_boundary_edge_slots: &'a Vec<i64>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            undetermined_continuity_edge_slots: &'a Vec<i64>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            resolved_face_slots: &'a Vec<i64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            resolved_active_face: Option<&'a FaceId>,
            #[serde(skip_serializing_if = "Option::is_none")]
            placement_face: Option<DesignPlacementFace>,
            #[serde(skip_serializing_if = "Option::is_none")]
            recipe_face_bindings: Option<&'a Vec<i64>>,
            next_record_index: u32,
            next_byte_offset: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            registered_recipe_frame: Option<RegisteredFaceRecipeFrame>,
        }
        BorrowedWire {
            id: &self.id,
            scope_record_index: self.scope_record_index,
            scope_reference_ordinal: self.scope_reference_ordinal,
            group_record_index: self.group_record_index(),
            group_member_ordinal: self.group_member_ordinal(),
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
            recipe_kind: self.recipe_kind,
            recipe_program_offset: self.recipe_program_offset,
            recipe_program: &self.recipe_program,
            recipe_node_offsets: SliceColumn::new(&self.recipe_nodes, |node| node.byte_offset),
            recipe_nodes: &self.recipe_nodes,
            candidate_faces: &self.candidate_faces,
            unreferenced_candidate_faces: &self.unreferenced_candidate_faces,
            alternate_selector_candidate_faces: &self.alternate_selector_candidate_faces,
            past_candidate_faces: &self.past_candidate_faces,
            preceding_candidate_faces: &self.preceding_candidate_faces,
            changed_candidate_faces: &self.changed_candidate_faces,
            historical_support_contexts: &self.historical_support_contexts,
            first_reference_support_contexts: &self.first_reference_support_contexts,
            tangent_boundary_edge_slots: &self.tangent_boundary_edge_slots,
            undetermined_continuity_edge_slots: &self.undetermined_continuity_edge_slots,
            resolved_face_slots: &self.resolved_face_slots,
            resolved_active_face: self.resolved_active_face.as_ref(),
            placement_face: self.placement_face,
            recipe_face_bindings: self.recipe_face_bindings.as_ref(),
            next_record_index: self.next_record_index,
            next_byte_offset: self.next_byte_offset,
            registered_recipe_frame: self.registered_recipe_frame,
        }
        .serialize(serializer)
    }
}

impl DesignFaceOperand {
    pub(crate) fn try_new(draft: DesignFaceOperandDraft) -> Result<Self, String> {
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
        let Some(recipe_index_delta @ 2..) =
            draft.recipe_record_index.checked_sub(draft.record_index)
        else {
            return Err("recipe_record_index disagrees with frame layout".into());
        };
        let frame = crate::records::frame_chain::RecordFrameChain::try_new(
            draft.record_index,
            draft.byte_offset,
            recipe_index_delta,
            0,
        )?;
        let value = Self {
            frame,
            recipe_index_delta,
            registered_recipe_frame: None,
            id: draft.id,
            scope_record_index: draft.scope_record_index,
            scope_reference_ordinal: draft.scope_reference_ordinal,
            group: draft.group,
            class_tag: draft.class_tag,
            paired_byte_offset: draft.paired_byte_offset,
            paired_class_tag: draft.paired_class_tag,
            recipe_record_byte_offset: draft.recipe_record_byte_offset,
            recipe_id: draft.recipe_id,
            recipe_prefix_bytes: (draft.recipe_prefix_bytes).into(),
            recipe_references: draft.recipe_references,
            recipe_kind: draft.recipe_kind,
            recipe_program_offset: draft.recipe_program_offset,
            recipe_program: draft.recipe_program,
            recipe_nodes: draft.recipe_nodes,
            recipe_search_exhaustions: 0,
            candidate_faces: draft.candidate_faces,
            unreferenced_candidate_faces: draft.unreferenced_candidate_faces,
            alternate_selector_candidate_faces: draft.alternate_selector_candidate_faces,
            past_candidate_faces: Vec::new(),
            preceding_candidate_faces: draft.preceding_candidate_faces,
            changed_candidate_faces: draft.changed_candidate_faces,
            historical_support_contexts: draft.historical_support_contexts,
            first_reference_support_contexts: Vec::new(),
            tangent_boundary_edge_slots: Vec::new(),
            undetermined_continuity_edge_slots: Vec::new(),
            resolved_face_slots: draft.resolved_face_slots,
            resolved_active_face: draft.resolved_active_face,
            placement_face: None,
            recipe_face_bindings: None,
            next_record_index: draft.next_record_index,
            next_byte_offset: draft.next_byte_offset,
        };
        if value.recipe_prefix_offset() != draft.recipe_prefix_offset {
            return Err("recipe_prefix_offset disagrees with frame layout".into());
        }
        Ok(value)
    }
    pub(crate) fn with_registered_recipe_frame(
        mut self,
        proof: Option<RegisteredFaceRecipeFrame>,
    ) -> Result<Self, String> {
        if let Some(frame) = proof {
            if frame.record_index != self.recipe_record_index()
                || frame.primary_offset != self.recipe_record_byte_offset
                || frame.record_index != self.next_record_index
                || frame.secondary_offset != self.next_byte_offset
                || frame.next_primary_index == Some(u64::from(frame.record_index))
                || frame
                    .secondary_offset
                    .checked_add(cadmpeg_core::decode::u64_from_index(
                        crate::layout::indexed_design_record_header::LEN,
                    ))
                    .is_none_or(|end| end > frame.end_offset)
            {
                return Err("registered recipe frame disagrees with operand".into());
            }
        }
        self.registered_recipe_frame = proof;
        Ok(self)
    }
    pub(crate) fn registered_recipe_frame(&self) -> Option<RegisteredFaceRecipeFrame> {
        self.registered_recipe_frame
    }
    #[cfg(test)]
    pub(crate) fn into_draft(self) -> DesignFaceOperandDraft {
        let record_index = self.record_index();
        let byte_offset = self.byte_offset();
        let recipe_record_index = self.recipe_record_index();
        let recipe_prefix_offset = self.recipe_prefix_offset();
        DesignFaceOperandDraft {
            id: self.id,
            scope_record_index: self.scope_record_index,
            scope_reference_ordinal: self.scope_reference_ordinal,
            group: self.group,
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
            recipe_kind: self.recipe_kind,
            recipe_program_offset: self.recipe_program_offset,
            recipe_program: self.recipe_program,
            recipe_nodes: self.recipe_nodes,
            candidate_faces: self.candidate_faces,
            unreferenced_candidate_faces: self.unreferenced_candidate_faces,
            alternate_selector_candidate_faces: self.alternate_selector_candidate_faces,
            preceding_candidate_faces: self.preceding_candidate_faces,
            changed_candidate_faces: self.changed_candidate_faces,
            historical_support_contexts: self.historical_support_contexts,
            resolved_face_slots: self.resolved_face_slots,
            resolved_active_face: self.resolved_active_face,
            next_record_index: self.next_record_index,
            next_byte_offset: self.next_byte_offset,
        }
    }
    pub(crate) fn record_index(&self) -> u32 {
        self.frame.index(0)
    }
    pub(crate) fn byte_offset(&self) -> u64 {
        self.frame.offset(0)
    }
    pub(crate) fn recipe_record_index(&self) -> u32 {
        self.frame.index(self.recipe_index_delta)
    }
    pub(crate) fn recipe_record_byte_offset(&self) -> u64 {
        self.recipe_record_byte_offset
    }
    pub(crate) fn recipe_prefix_offset(&self) -> u64 {
        self.recipe_record_byte_offset + 11
    }
    pub(crate) fn next_byte_offset(&self) -> u64 {
        self.next_byte_offset
    }
}

/// Unadmitted `DesignFaceOperand` fields.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DesignFaceOperandDraft {
    /// Globally unique deterministic identifier for this native operand.
    pub(crate) id: String,
    /// Owning parameter-scope record.
    pub(crate) scope_record_index: u32,
    /// Zero-based position in the scope's ordered reference table.
    pub(crate) scope_reference_ordinal: u32,
    /// Owning construction-operand group, absent for a direct scope operand.
    pub(crate) group: Option<DesignOperandGroup>,
    /// Primary indexed-record identity named by a face operand group.
    pub(crate) record_index: u32,
    /// Byte offset of the primary indexed-record header.
    pub(crate) byte_offset: u64,
    /// Source per-file dynamic three-digit ASCII primary class tag.
    pub(crate) class_tag: DesignClassTag,
    /// Byte offset of the same-index paired header.
    pub(crate) paired_byte_offset: u64,
    /// Source per-file dynamic three-digit ASCII paired class tag.
    pub(crate) paired_class_tag: DesignClassTag,
    /// Indexed record containing the face regeneration recipe.
    pub(crate) recipe_record_index: u32,
    /// Byte offset of the recipe record's indexed header.
    pub(crate) recipe_record_byte_offset: u64,
    /// Native construction-recipe arena id.
    pub(crate) recipe_id: String,
    /// Byte offset of the recipe-specific prefix after the indexed header.
    pub(crate) recipe_prefix_offset: u64,
    /// Complete recipe-specific prefix before the length-prefixed family name.
    pub(crate) recipe_prefix_bytes: Vec<u8>,
    /// Persistent Design selector/reference entries decoded from the prefix.
    pub(crate) recipe_references: Vec<DesignRecipeReference>,
    /// Exact face-recipe family.
    pub(crate) recipe_kind: ConstructionRecipeKind,
    /// Byte offset of the first i32 after the framed recipe-family name.
    pub(crate) recipe_program_offset: u64,
    /// Complete post-name i32 program ending at the next indexed record.
    pub(crate) recipe_program: Vec<i32>,
    /// Ordered nodes partitioning the program after its three-word header.
    pub(crate) recipe_nodes: Vec<DesignFaceRecipeNode>,
    /// Active solved faces carrying the recipe's persistent Design reference.
    pub(crate) candidate_faces: Vec<FaceId>,
    /// Candidate faces not explicitly named as topology context by a prefix
    /// selector carrying the recipe's own Design reference.
    pub(crate) unreferenced_candidate_faces: Vec<FaceId>,
    /// Faces named by a prefix operand carrying the recipe's own token and
    /// Design reference under a different native selector.
    pub(crate) alternate_selector_candidate_faces: Vec<FaceId>,
    /// Candidate faces present in the ASM topology immediately preceding the
    /// owning feature.
    pub(crate) preceding_candidate_faces: Vec<FaceId>,
    /// Preceding candidate faces deleted or updated by the owning feature's
    /// exact ASM state transition.
    pub(crate) changed_candidate_faces: Vec<FaceId>,
    /// Active candidates mapped through an invariant surface carrier to face
    /// owners in the immediately preceding historical topology.
    pub(crate) historical_support_contexts: Vec<DesignHistoricalFaceSupportContext>,
    /// Ordered stable historical face slots proven by the preceding topology
    /// or exact feature transition.
    pub(crate) resolved_face_slots: Vec<i64>,
    /// Current active-BREP face identity proven by a legacy Extrude recipe
    /// when no preceding historical slot exists.
    pub(crate) resolved_active_face: Option<FaceId>,
    /// Identity of the indexed record following the operand frame.
    pub(crate) next_record_index: u32,
    /// Byte offset of the indexed record following the operand frame.
    pub(crate) next_byte_offset: u64,
}

/// Face-selection operand owned by a parameter scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DesignFaceOperandWire {
    /// Globally unique deterministic identifier for this native operand.
    id: String,
    /// Owning parameter-scope record.
    scope_record_index: u32,
    /// Zero-based position in the scope's ordered reference table.
    scope_reference_ordinal: u32,
    /// Owning construction-operand group, absent for a direct scope operand.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_group_record_index"
    )]
    group_record_index: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_group_member_ordinal"
    )]
    group_member_ordinal: Option<u32>,
    /// Primary indexed-record identity named by a face operand group.
    record_index: u32,
    /// Byte offset of the primary indexed-record header.
    byte_offset: u64,
    /// Source per-file dynamic three-digit ASCII primary class tag.
    class_tag: String,
    /// Byte offset of the same-index paired header.
    paired_byte_offset: u64,
    /// Source per-file dynamic three-digit ASCII paired class tag.
    paired_class_tag: String,
    /// Indexed record containing the face regeneration recipe.
    recipe_record_index: u32,
    /// Byte offset of the recipe record's indexed header.
    recipe_record_byte_offset: u64,
    /// Native construction-recipe arena id.
    recipe_id: String,
    /// Byte offset of the recipe-specific prefix after the indexed header.
    recipe_prefix_offset: u64,
    /// Complete recipe-specific prefix before the length-prefixed family name.
    recipe_prefix_bytes: NativeBytes<Vec<u8>>,
    /// Persistent Design selector/reference entries decoded from the prefix.
    recipe_references: Vec<DesignRecipeReference>,
    /// Exact face-recipe family.
    recipe_kind: ConstructionRecipeKind,
    /// Byte offset of the first i32 after the framed recipe-family name.
    recipe_program_offset: u64,
    /// Complete post-name i32 program ending at the next indexed record.
    recipe_program: Vec<i32>,
    /// Byte offsets of the `[-1, -1, 2]` node openers declared by the program.
    recipe_node_offsets: Vec<u64>,
    /// Ordered nodes partitioning the program after its three-word header.
    recipe_nodes: Vec<DesignFaceRecipeNode>,
    /// Active solved faces carrying the recipe's persistent Design reference.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    candidate_faces: Vec<FaceId>,
    /// Candidate faces not explicitly named as topology context by a prefix
    /// selector carrying the recipe's own Design reference.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unreferenced_candidate_faces: Vec<FaceId>,
    /// Faces named by a prefix operand carrying the recipe's own token and
    /// Design reference under a different native selector.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    alternate_selector_candidate_faces: Vec<FaceId>,
    /// Further faces of bodies outside the current model that the recipe of a
    /// Work Plane or Work Axis without a bound history names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    past_candidate_faces: Vec<FaceId>,
    /// Candidate faces present in the ASM topology immediately preceding the
    /// owning feature.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    preceding_candidate_faces: Vec<FaceId>,
    /// Preceding candidate faces deleted or updated by the owning feature's
    /// exact ASM state transition.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    changed_candidate_faces: Vec<FaceId>,
    /// Active candidates mapped through an invariant surface carrier to face
    /// owners in the immediately preceding historical topology.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    historical_support_contexts: Vec<DesignHistoricalFaceSupportContext>,
    /// Faces of the first recipe reference mapped through an invariant
    /// surface carrier to face owners in the immediately preceding historical
    /// topology.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    first_reference_support_contexts: Vec<DesignHistoricalFaceSupportContext>,
    /// Loop edges of the support-context boundaries of a Chamfer bounded-face
    /// operand whose two adjacent faces meet with tangent continuity.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tangent_boundary_edge_slots: Vec<i64>,
    /// Loop edges of the support-context boundaries of a Chamfer bounded-face
    /// operand whose continuity the preceding topology does not determine.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    undetermined_continuity_edge_slots: Vec<i64>,
    /// Ordered stable historical face slots proven by the preceding topology
    /// or exact feature transition.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    resolved_face_slots: Vec<i64>,
    /// Current active-BREP face identity proven by a legacy Extrude recipe
    /// when no preceding historical slot exists.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_resolved_active_face"
    )]
    resolved_active_face: Option<FaceId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_placement_face"
    )]
    placement_face: Option<DesignPlacementFace>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_recipe_face_bindings"
    )]
    recipe_face_bindings: Option<Vec<i64>>,
    /// Identity of the indexed record following the operand frame.
    next_record_index: u32,
    /// Byte offset of the indexed record following the operand frame.
    next_byte_offset: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_registered_recipe_frame"
    )]
    registered_recipe_frame: Option<RegisteredFaceRecipeFrame>,
}

impl TryFrom<DesignFaceOperandWire> for DesignFaceOperand {
    type Error = String;
    fn try_from(wire: DesignFaceOperandWire) -> Result<Self, Self::Error> {
        if !wire
            .recipe_node_offsets
            .iter()
            .copied()
            .eq(wire.recipe_nodes.iter().map(|node| node.byte_offset))
        {
            return Err("recipe_node_offsets must match recipe_nodes byte_offset values".into());
        }
        let group = match (wire.group_record_index, wire.group_member_ordinal) {
            (None, None) => None,
            (Some(group_record_index), Some(group_member_ordinal)) => Some(DesignOperandGroup {
                group_record_index,
                group_member_ordinal,
            }),
            _ => {
                return Err(
                    "group_record_index and group_member_ordinal must occur together".into(),
                )
            }
        };
        let proof = wire.registered_recipe_frame;
        let placement_face = wire.placement_face;
        let recipe_face_bindings = wire.recipe_face_bindings;
        let past_candidate_faces = wire.past_candidate_faces;
        let first_reference_support_contexts = wire.first_reference_support_contexts;
        let tangent_boundary_edge_slots = wire.tangent_boundary_edge_slots;
        let undetermined_continuity_edge_slots = wire.undetermined_continuity_edge_slots;
        let mut operand = Self::try_new(DesignFaceOperandDraft {
            id: wire.id,
            scope_record_index: wire.scope_record_index,
            scope_reference_ordinal: wire.scope_reference_ordinal,
            group,
            record_index: wire.record_index,
            byte_offset: wire.byte_offset,
            class_tag: wire.class_tag.try_into()?,
            paired_byte_offset: wire.paired_byte_offset,
            paired_class_tag: wire.paired_class_tag.try_into()?,
            recipe_record_index: wire.recipe_record_index,
            recipe_record_byte_offset: wire.recipe_record_byte_offset,
            recipe_id: wire.recipe_id,
            recipe_prefix_offset: wire.recipe_prefix_offset,
            recipe_prefix_bytes: wire.recipe_prefix_bytes.into_inner(),
            recipe_references: wire.recipe_references,
            recipe_kind: wire.recipe_kind,
            recipe_program_offset: wire.recipe_program_offset,
            recipe_program: wire.recipe_program,
            recipe_nodes: wire.recipe_nodes,
            candidate_faces: wire.candidate_faces,
            unreferenced_candidate_faces: wire.unreferenced_candidate_faces,
            alternate_selector_candidate_faces: wire.alternate_selector_candidate_faces,
            preceding_candidate_faces: wire.preceding_candidate_faces,
            changed_candidate_faces: wire.changed_candidate_faces,
            historical_support_contexts: wire.historical_support_contexts,
            resolved_face_slots: wire.resolved_face_slots,
            resolved_active_face: wire.resolved_active_face,
            next_record_index: wire.next_record_index,
            next_byte_offset: wire.next_byte_offset,
        })?
        .with_registered_recipe_frame(proof)?;
        operand.placement_face = placement_face;
        operand.recipe_face_bindings = recipe_face_bindings;
        operand.past_candidate_faces = past_candidate_faces;
        operand.first_reference_support_contexts = first_reference_support_contexts;
        operand.tangent_boundary_edge_slots = tangent_boundary_edge_slots;
        operand.undetermined_continuity_edge_slots = undetermined_continuity_edge_slots;
        Ok(operand)
    }
}

#[cfg(test)]
impl From<DesignFaceOperand> for DesignFaceOperandWire {
    fn from(mut operand: DesignFaceOperand) -> Self {
        let registered_recipe_frame = operand.registered_recipe_frame;
        let placement_face = operand.placement_face;
        let recipe_face_bindings = operand.recipe_face_bindings.take();
        let past_candidate_faces = std::mem::take(&mut operand.past_candidate_faces);
        let first_reference_support_contexts =
            std::mem::take(&mut operand.first_reference_support_contexts);
        let tangent_boundary_edge_slots = std::mem::take(&mut operand.tangent_boundary_edge_slots);
        let undetermined_continuity_edge_slots =
            std::mem::take(&mut operand.undetermined_continuity_edge_slots);
        let operand = operand.into_draft();
        let recipe_node_offsets = operand
            .recipe_nodes
            .iter()
            .map(|node| node.byte_offset)
            .collect();
        Self {
            id: operand.id,
            scope_record_index: operand.scope_record_index,
            scope_reference_ordinal: operand.scope_reference_ordinal,
            group_record_index: operand.group.map(|group| group.group_record_index),
            group_member_ordinal: operand.group.map(|group| group.group_member_ordinal),
            record_index: operand.record_index,
            byte_offset: operand.byte_offset,
            class_tag: operand.class_tag.into(),
            paired_byte_offset: operand.paired_byte_offset,
            paired_class_tag: operand.paired_class_tag.into(),
            recipe_record_index: operand.recipe_record_index,
            recipe_record_byte_offset: operand.recipe_record_byte_offset,
            recipe_id: operand.recipe_id,
            recipe_prefix_offset: operand.recipe_prefix_offset,
            recipe_prefix_bytes: (operand.recipe_prefix_bytes).into(),
            recipe_references: operand.recipe_references,
            recipe_kind: operand.recipe_kind,
            recipe_program_offset: operand.recipe_program_offset,
            recipe_program: operand.recipe_program,
            recipe_node_offsets,
            recipe_nodes: operand.recipe_nodes,
            candidate_faces: operand.candidate_faces,
            unreferenced_candidate_faces: operand.unreferenced_candidate_faces,
            alternate_selector_candidate_faces: operand.alternate_selector_candidate_faces,
            past_candidate_faces,
            preceding_candidate_faces: operand.preceding_candidate_faces,
            changed_candidate_faces: operand.changed_candidate_faces,
            historical_support_contexts: operand.historical_support_contexts,
            first_reference_support_contexts,
            tangent_boundary_edge_slots,
            undetermined_continuity_edge_slots,
            resolved_face_slots: operand.resolved_face_slots,
            resolved_active_face: operand.resolved_active_face,
            placement_face,
            recipe_face_bindings,
            next_record_index: operand.next_record_index,
            next_byte_offset: operand.next_byte_offset,
            registered_recipe_frame,
        }
    }
}

impl DesignFaceOperand {
    pub(crate) fn is_terminal_face_recipe(&self) -> bool {
        self.recipe_kind == ConstructionRecipeKind::Face
            && self.recipe_program.as_slice() == [0, -1]
            && self.recipe_nodes.is_empty()
    }

    pub(crate) fn group_record_index(&self) -> Option<u32> {
        self.group.map(|group| group.group_record_index)
    }

    pub(crate) fn group_member_ordinal(&self) -> Option<u32> {
        self.group.map(|group| group.group_member_ordinal)
    }
}

/// Native source-shape carrier owned by a `Face` parameter scope.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(try_from = "DesignFaceSourceGroupWire")]
pub(crate) struct DesignFaceSourceGroup {
    /// Globally unique deterministic identifier for this native record.
    pub(crate) id: String,
    /// Owning `Face` parameter-scope record.
    pub(crate) scope_record_index: u32,
    /// Zero-based position of the source carrier in the scope reference table.
    pub(crate) carrier_reference_ordinal: u32,
    /// Indexed record carrying the ordered source-shape references.
    pub(crate) carrier_record_index: u32,
    /// Source interval from the carrier header to its paired header.
    pub(crate) carrier_span: NonEmptyByteSpan,
    /// Source per-file dynamic three-digit ASCII primary class tag.
    pub(crate) carrier_class_tag: DesignClassTag,
    /// Indexed record paired with the source carrier.
    pub(crate) paired_record_index: u32,
    /// Source per-file dynamic three-digit ASCII paired class tag.
    pub(crate) paired_class_tag: DesignClassTag,
    /// Ordered persistent source-shape identities.
    pub(crate) source_members: Vec<Located<DesignFaceSourceMember>>,
    /// Sketch-profile operand of each source pair, in source-member order, or
    /// no entries when no operand parses.
    pub(crate) source_profiles: Vec<Option<DesignSketchProfileOperand>>,
}

#[cfg(test)]
thread_local! {
    static FACE_SOURCE_GROUP_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Clone for DesignFaceSourceGroup {
    fn clone(&self) -> Self {
        #[cfg(test)]
        FACE_SOURCE_GROUP_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        Self {
            id: self.id.clone(),
            scope_record_index: self.scope_record_index,
            carrier_reference_ordinal: self.carrier_reference_ordinal,
            carrier_record_index: self.carrier_record_index,
            carrier_span: self.carrier_span,
            carrier_class_tag: self.carrier_class_tag.clone(),
            paired_record_index: self.paired_record_index,
            paired_class_tag: self.paired_class_tag.clone(),
            source_members: self.source_members.clone(),
            source_profiles: self.source_profiles.clone(),
        }
    }
}

impl Serialize for DesignFaceSourceGroup {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct WireRef<'a> {
            id: &'a str,
            scope_record_index: u32,
            carrier_reference_ordinal: u32,
            carrier_record_index: u32,
            carrier_byte_offset: u64,
            carrier_class_tag: &'a str,
            carrier_frame_length: u64,
            paired_record_index: u32,
            paired_byte_offset: u64,
            paired_class_tag: &'a str,
            source_reference_offsets: SliceColumn<'a, Located<DesignFaceSourceMember>, u64>,
            source_members:
                SliceColumn<'a, Located<DesignFaceSourceMember>, &'a DesignFaceSourceMember>,
            #[serde(skip_serializing_if = "<[_]>::is_empty")]
            source_profiles: &'a [Option<DesignSketchProfileOperand>],
        }
        WireRef {
            id: &self.id,
            scope_record_index: self.scope_record_index,
            carrier_reference_ordinal: self.carrier_reference_ordinal,
            carrier_record_index: self.carrier_record_index,
            carrier_byte_offset: self.carrier_span.start(),
            carrier_class_tag: self.carrier_class_tag.as_str(),
            carrier_frame_length: self.carrier_span.byte_len(),
            paired_record_index: self.paired_record_index,
            paired_byte_offset: self.carrier_span.end(),
            paired_class_tag: self.paired_class_tag.as_str(),
            source_reference_offsets: SliceColumn::new(&self.source_members, |member| {
                member.offset
            }),
            source_members: SliceColumn::new(&self.source_members, |member| &member.value),
            source_profiles: &self.source_profiles,
        }
        .serialize(serializer)
    }
}

/// Native source-shape carrier owned by a `Face` parameter scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DesignFaceSourceGroupWire {
    /// Globally unique deterministic identifier for this native record.
    id: String,
    /// Owning `Face` parameter-scope record.
    scope_record_index: u32,
    /// Zero-based position of the source carrier in the scope reference table.
    carrier_reference_ordinal: u32,
    /// Indexed record carrying the ordered source-shape references.
    carrier_record_index: u32,
    /// Byte offset of the source carrier's indexed header.
    carrier_byte_offset: u64,
    /// Source per-file dynamic three-digit ASCII primary class tag.
    carrier_class_tag: String,
    /// Bytes from the carrier header to its paired carrier header.
    carrier_frame_length: u64,
    /// Indexed record paired with the source carrier.
    paired_record_index: u32,
    /// Byte offset of the paired carrier's indexed header.
    paired_byte_offset: u64,
    /// Source per-file dynamic three-digit ASCII paired class tag.
    paired_class_tag: String,
    /// Absolute byte offsets of the marked source-reference slots.
    source_reference_offsets: Vec<u64>,
    /// Ordered persistent source-shape identities.
    source_members: Vec<DesignFaceSourceMember>,
    /// Sketch-profile operand of each source pair, in source-member order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    source_profiles: Vec<Option<DesignSketchProfileOperand>>,
}

impl TryFrom<DesignFaceSourceGroupWire> for DesignFaceSourceGroup {
    type Error = String;
    fn try_from(wire: DesignFaceSourceGroupWire) -> Result<Self, Self::Error> {
        if wire.source_members.len() != wire.source_reference_offsets.len() {
            return Err(
                "source_members and source_reference_offsets must have equal lengths".into(),
            );
        }
        if !wire.source_profiles.is_empty()
            && wire.source_profiles.len() != wire.source_members.len()
        {
            return Err("source_profiles must be empty or match source_members in length".into());
        }
        let carrier_span = NonEmptyByteSpan::new(wire.carrier_byte_offset, wire.paired_byte_offset)
            .ok_or("paired_byte_offset must follow carrier_byte_offset")?;
        if wire.carrier_frame_length != carrier_span.byte_len() {
            return Err("carrier_frame_length must match the carrier byte span".into());
        }
        Ok(Self {
            carrier_span,
            source_members: wire
                .source_members
                .into_iter()
                .zip(wire.source_reference_offsets)
                .map(|(value, offset)| Located { value, offset })
                .collect(),
            source_profiles: wire.source_profiles,
            id: wire.id,
            scope_record_index: wire.scope_record_index,
            carrier_reference_ordinal: wire.carrier_reference_ordinal,
            carrier_record_index: wire.carrier_record_index,
            carrier_class_tag: wire.carrier_class_tag.try_into()?,
            paired_record_index: wire.paired_record_index,
            paired_class_tag: wire.paired_class_tag.try_into()?,
        })
    }
}

#[cfg(test)]
impl From<DesignFaceSourceGroup> for DesignFaceSourceGroupWire {
    fn from(group: DesignFaceSourceGroup) -> Self {
        let (source_members, source_reference_offsets) = group
            .source_members
            .into_iter()
            .map(|member| (member.value, member.offset))
            .unzip();
        Self {
            source_members,
            source_reference_offsets,
            source_profiles: group.source_profiles,
            id: group.id,
            scope_record_index: group.scope_record_index,
            carrier_reference_ordinal: group.carrier_reference_ordinal,
            carrier_record_index: group.carrier_record_index,
            carrier_byte_offset: group.carrier_span.start(),
            carrier_class_tag: group.carrier_class_tag.into(),
            carrier_frame_length: group.carrier_span.byte_len(),
            paired_record_index: group.paired_record_index,
            paired_byte_offset: group.carrier_span.end(),
            paired_class_tag: group.paired_class_tag.into(),
        }
    }
}

/// Persistent source-shape identity named by a `Face` source carrier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignFaceSourceMember {
    /// Indexed record named by the carrier's source-reference slot.
    pub(crate) record_index: u32,
    /// Byte offset of the persistent-identity record's indexed header.
    pub(crate) byte_offset: u64,
    /// Source per-file dynamic three-digit ASCII identity class tag.
    pub(crate) class_tag: DesignClassTag,
    /// Fixed persistent identity carried by the source record.
    pub(crate) persistent_identity: DesignConstructionPersistentIdentity,
}

/// One length-delimited node in a face regeneration recipe program.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignFaceRecipeNode {
    /// Byte offset of the node's `[-1, -1, 2]` opener.
    pub(crate) byte_offset: u64,
    /// Exclusive byte offset of the next node or the operand's following record.
    pub(crate) end_byte_offset: u64,
    /// Complete node words, including the three-word opener.
    pub(crate) program: Vec<i32>,
    /// Topology recipe structure following the node opener.
    pub(crate) recipe_structure: Option<DesignFaceRecipeStructure>,
}

/// Structured topology program following a face-recipe node opener.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(crate) struct DesignFaceRecipeStructure {
    /// Scalar before the prelude delimiters.
    pub(crate) root: i32,
    /// Two scalar prelude runs before the first side clause. The second
    /// counts the side clauses.
    pub(crate) prelude: [i32; 2],
    /// Ordered topology side clauses, one or two.
    pub(crate) sides: Vec<DesignTopologyRecipeSide>,
    /// Scalar carried by the optional `[-1, value, -1, 0, 0, -1]` postlude.
    #[serde(
        default,
        rename = "postlude",
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_face_recipe_postlude"
    )]
    pub(crate) postlude_value: Option<i32>,
}

/// The zero-based prefix-operand ordinal of each recipe reference, or `None`
/// when a packed-token reference has no preceding operand to extend.
pub(crate) fn prefix_operand_ordinals(references: &[DesignRecipeReference]) -> Option<Vec<usize>> {
    #[cfg(test)]
    PREFIX_NUMBERING_COUNT.set(PREFIX_NUMBERING_COUNT.get() + 1);
    field_ordinals(references.iter().map(|reference| {
        // The names of one counted operand share its ordinal.
        let field = reference.operand_offset.map_or(
            (reference.selector_offset, reference.token_offset),
            |offset| (offset, offset),
        );
        (field, reference.has_packed_token())
    }))
}

/// Number `(field, packed)` pairs: a repeated field keeps its ordinal, a new
/// packed field takes the preceding ordinal, and any other field the next one.
fn field_ordinals<K: Eq + Hash>(fields: impl Iterator<Item = (K, bool)>) -> Option<Vec<usize>> {
    let mut known = HashMap::new();
    let mut ordinals = Vec::new();
    let mut operand_count = 0;
    for (field, packed) in fields {
        let ordinal = match known.entry(field) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => *entry.insert(if packed {
                *ordinals.last()?
            } else {
                operand_count += 1;
                operand_count - 1
            }),
        };
        ordinals.push(ordinal);
    }
    Some(ordinals)
}

/// The number of prefix operands that `ordinals` numbers.
pub(crate) fn prefix_operand_count(ordinals: &[usize]) -> usize {
    ordinals.iter().max().map_or(0, |ordinal| ordinal + 1)
}

#[cfg(test)]
std::thread_local! {
    static PREFIX_NUMBERING_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How often `work` numbers the prefix operands of a recipe on this thread.
#[cfg(test)]
pub(crate) fn count_prefix_numberings(work: impl FnOnce()) -> usize {
    let before = PREFIX_NUMBERING_COUNT.get();
    work();
    PREFIX_NUMBERING_COUNT.get() - before
}

impl DesignFaceRecipeNode {
    pub(crate) fn has_two_side_clauses(&self) -> bool {
        self.recipe_structure
            .as_ref()
            .is_some_and(|structure| structure.sides.len() == 2)
    }
}

impl DesignFaceRecipeStructure {
    /// Whether the node has two endpoint clauses and valid operand ordinals.
    pub(crate) fn has_valid_operand_ordinals(&self, references: &[DesignRecipeReference]) -> bool {
        self.sides.len() == 2 && self.has_valid_boundary_edge_ordinals(references)
    }

    /// Whether the node has one or two endpoint clauses, as its second
    /// prelude value states, and every ordinal names a prefix operand. A
    /// one-clause node names a closed boundary edge.
    pub(crate) fn has_valid_boundary_edge_ordinals(
        &self,
        references: &[DesignRecipeReference],
    ) -> bool {
        prefix_operand_ordinals(references).is_some_and(|ordinals| {
            self.has_boundary_edge_ordinals_below(prefix_operand_count(&ordinals))
        })
    }

    /// `has_valid_operand_ordinals` for a recipe of `operand_count` prefix
    /// operands.
    pub(crate) fn has_operand_ordinals_below(&self, operand_count: usize) -> bool {
        self.sides.len() == 2 && self.has_boundary_edge_ordinals_below(operand_count)
    }

    /// `has_valid_boundary_edge_ordinals` for a recipe of `operand_count`
    /// prefix operands.
    pub(crate) fn has_boundary_edge_ordinals_below(&self, operand_count: usize) -> bool {
        let in_range =
            |value: i32| usize::try_from(value).is_ok_and(|ordinal| ordinal < operand_count);
        matches!(self.prelude[1], 1 | 2)
            && usize::try_from(self.prelude[1]).is_ok_and(|count| count == self.sides.len())
            && in_range(self.root)
            && in_range(self.prelude[0])
            && self.sides.iter().all(|side| side.values().all(in_range))
    }
}

impl Serialize for DesignFaceRecipeStructure {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let count = if self.postlude_value.is_some() { 4 } else { 3 };
        let mut row = serializer.serialize_struct("DesignFaceRecipeStructure", count)?;
        row.serialize_field("root", &self.root)?;
        row.serialize_field("prelude", &self.prelude)?;
        row.serialize_field("sides", &self.sides)?;
        if let Some(value) = self.postlude_value {
            row.serialize_field("postlude", &[-1, value, -1, 0, 0, -1])?;
        }
        row.end()
    }
}

fn deserialize_face_recipe_postlude<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<i32>, D::Error> {
    let words = Vec::<i32>::deserialize(deserializer)?;
    match words.as_slice() {
        [] => Ok(None),
        [-1, value, -1, 0, 0, -1] => Ok(Some(*value)),
        _ => Err(serde::de::Error::custom(
            "postlude must be empty or [-1, value, -1, 0, 0, -1]",
        )),
    }
}

cadmpeg_core::named_optional_field!(
    deserialize_registered_recipe_frame,
    RegisteredFaceRecipeFrame,
    "registered_recipe_frame"
);

cadmpeg_core::named_optional_field!(deserialize_group_record_index, u32, "group_record_index");

cadmpeg_core::named_optional_field!(
    deserialize_group_member_ordinal,
    u32,
    "group_member_ordinal"
);

cadmpeg_core::named_optional_field!(
    deserialize_resolved_active_face,
    FaceId,
    "resolved_active_face"
);

#[cfg(test)]
mod tests;

mod identity_rewrite;
