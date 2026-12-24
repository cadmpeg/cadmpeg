// SPDX-License-Identifier: Apache-2.0
//! Surface operations: stitch, extend, offset, trim, rule and patch.

use crate::records::{
    feature::direction_frame::DesignDirectionFrame, feature::scope::DesignWorkPlaneInputSelection,
    feature::work_geometry::POINT_DIRECTION_TYPE_GUID, identity::NonEmptyVec,
    mesh::DesignRelaxedGuidText, references::DesignClassTag,
    topology::construction::DesignConstructionOperandGroup,
    topology::edge_identity::DesignEdgeOperand, topology::extrude_selection::DesignOperandRole,
};
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignReplaceFaceOperation {
    pub(crate) tangent_chain: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_replace_face_flagged_prefix_word"
    )]
    pub(crate) flagged_prefix_word: Option<u32>,
    pub(crate) replacement_group_record_indices: Vec<u32>,
    pub(crate) target_group_record_indices: Vec<u32>,
    pub(crate) trailing_identity: DesignRelaxedGuidText,
}

cadmpeg_core::named_optional_field!(
    deserialize_replace_face_flagged_prefix_word,
    u32,
    "flagged_prefix_word"
);

/// Fixed operation records named by a `SurfaceStitch` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignSurfaceStitchOperation {
    /// Positive maximum stitched-boundary gap in centimetres.
    pub(crate) gap_tolerance: PositiveReal,
    /// Byte offset of `gap_tolerance`.
    pub(crate) gap_tolerance_offset: u64,
    /// Indexed tolerance-record identity.
    pub(crate) tolerance_record_index: u32,
    /// Indexed operation-settings record identity.
    pub(crate) settings_record_index: u32,
}

/// Fixed construction records named by a `SurfaceExtend` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignSurfaceExtendOperation {
    /// Signed extension distance in source centimetres.
    pub(crate) distance: FiniteReal,
    /// Byte offset of `distance`.
    pub(crate) distance_offset: u64,
    /// Indexed scalar record carrying `distance`.
    pub(crate) distance_record_index: u32,
    /// Indexed boundary-carrier record.
    pub(crate) boundary_record_index: u32,
    /// Compact flag record named by the boundary group's trailing reference.
    pub(crate) boundary_reference_record_index: u32,
    /// Byte offset of `boundary_reference_record_index`'s marked reference.
    pub(crate) boundary_reference_offset: u64,
    /// Ordered edge-recipe records contained by the boundary carrier.
    pub(crate) edge_record_indices: Vec<u32>,
    /// Modelling tolerance in source centimetres.
    pub(crate) tolerance: cadmpeg_ir::scalar::PositiveReal,
    /// Byte offset of `tolerance`.
    pub(crate) tolerance_offset: u64,
    /// Extension-method code of the scope prologue.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_extend_method_code"
    )]
    pub(crate) method_code: Option<u32>,
    /// Byte offset of `method_code`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_extend_method_code_offset"
    )]
    pub(crate) method_code_offset: Option<u64>,
}

cadmpeg_core::named_optional_field!(deserialize_extend_method_code, u32, "method_code");
cadmpeg_core::named_optional_field!(
    deserialize_extend_method_code_offset,
    u64,
    "method_code_offset"
);

impl DesignSurfaceExtendOperation {
    /// The extension law that `method_code` names.
    pub(crate) fn extension(&self) -> SurfaceExtension {
        match self.method_code {
            Some(0) => SurfaceExtension::Perpendicular,
            Some(1) => SurfaceExtension::Natural,
            Some(2) => SurfaceExtension::Linear,
            _ => SurfaceExtension::Unresolved,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignSurfaceUntrimOperation {
    pub(crate) loops: DesignSurfaceUntrimLoops,
    pub(crate) loops_offset: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_untrim_extension"
    )]
    pub(crate) extension: Option<FiniteReal>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_untrim_extension_offset"
    )]
    pub(crate) extension_offset: Option<u64>,
    pub(crate) extension_record_index: u32,
    pub(crate) face_group_record_index: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) loop_group_record_indices: Vec<u32>,
    pub(crate) padded: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_untrim_trailing_identity"
    )]
    pub(crate) trailing_identity: Option<crate::records::mesh::DesignRelaxedGuidText>,
}

cadmpeg_core::named_optional_field!(deserialize_untrim_extension, FiniteReal, "extension");
cadmpeg_core::named_optional_field!(deserialize_untrim_extension_offset, u64, "extension_offset");
cadmpeg_core::named_optional_field!(
    deserialize_untrim_trailing_identity,
    crate::records::mesh::DesignRelaxedGuidText,
    "trailing_identity"
);

impl DesignSurfaceUntrimOperation {
    pub(crate) fn new(
        loops: DesignSurfaceUntrimLoops,
        loops_offset: u64,
        extension_record_index: u32,
        face_group_record_index: u32,
    ) -> Self {
        Self {
            loops,
            loops_offset,
            extension: None,
            extension_offset: None,
            extension_record_index,
            face_group_record_index,
            loop_group_record_indices: Vec::new(),
            padded: true,
            trailing_identity: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignSurfaceUntrimLoops {
    All,
    Internal,
    External,
    Manual,
}

/// Source selection form named by a `SurfaceOffset` scope.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(crate) enum DesignSurfaceOffsetSupport {
    /// A boundary carrier followed by edge recipes.
    BoundaryCarrier {
        /// Indexed boundary-carrier record.
        boundary_record_index: u32,
        /// Additional indexed reference carried by the boundary tail.
        boundary_reference_record_index: u32,
        /// Byte offset of `boundary_reference_record_index`'s marked reference.
        boundary_reference_offset: u64,
        /// Ordered edge-recipe records contained by the boundary carrier.
        edge_record_indices: Vec<u32>,
        /// Modelling tolerance in source centimetres.
        tolerance: cadmpeg_ir::scalar::PositiveReal,
        /// Byte offset of `tolerance`.
        tolerance_offset: u64,
    },
    /// Counted role-0x41 groups containing bounded-face recipes.
    FaceGroups {
        /// Ordered construction-group records named by the scope.
        group_record_indices: Vec<u32>,
    },
    BodyCarrier {
        boundary_record_index: u32,
        boundary_reference_record_index: u32,
        boundary_reference_offset: u64,
        body_record_index: u32,
        tolerance: cadmpeg_ir::scalar::PositiveReal,
        tolerance_offset: u64,
    },
}

/// Fixed construction records named by a `SurfaceOffset` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignSurfaceOffsetOperation {
    /// Signed offset distance in source centimetres.
    pub(crate) distance: FiniteReal,
    /// Byte offset of `distance`.
    pub(crate) distance_offset: u64,
    /// Indexed scalar record carrying `distance`.
    pub(crate) distance_record_index: u32,
    /// Exact source selection form.
    pub(crate) support: DesignSurfaceOffsetSupport,
}

/// One indexed record in the auxiliary chain preceding a `SurfaceTrim` cell table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignSurfaceTrimChainRecord {
    /// Indexed record identity.
    pub(crate) record_index: u32,
    /// Primary indexed-header byte offset.
    pub(crate) byte_offset: u64,
    /// Source per-file dynamic class tag.
    pub(crate) class_tag: DesignClassTag,
    /// Bytes from the primary header to the following indexed header.
    pub(crate) frame_length: u64,
}

/// One entry of a `SurfaceTrim` cell table: a record that generates topology of
/// the operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignSurfaceTrimCellEntry {
    /// Indexed identity of the generating record.
    pub(crate) record_index: u32,
    /// Byte offset of the marked reference to the record.
    pub(crate) record_reference_offset: u64,
    /// One-based entry value. The names of the topology that the record
    /// generates have this value as their token.
    pub(crate) ordinal: u64,
    /// Byte offset of the serialized entry ordinal.
    pub(crate) ordinal_offset: u64,
}

/// One piece of a face that a `SurfaceTrim` operation removes.
///
/// A removed region is connected and can have pieces of several faces.
///
/// The recipe of a removed piece names the piece itself by its first operand:
/// the name of the divided face, whose token integer is the one-based number
/// of the piece.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignSurfaceTrimPiece {
    /// Position of the removed region in the scope's run of piece lists.
    pub(crate) region_ordinal: u32,
    /// Indexed record of the bounded-face recipe of the piece.
    pub(crate) record_index: u32,
    /// Persistent token of the divided face.
    pub(crate) token: String,
    /// One-based number of the piece in the partition of the face.
    pub(crate) number: std::num::NonZeroU32,
    /// Design references of the divided face.
    pub(crate) design_references: Vec<i64>,
    /// The partition of the face, read from the states around the operation.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_trim_partition"
    )]
    pub(crate) partition: Option<DesignSurfaceTrimPartition>,
}

/// The face that a trim divides and the number of its pieces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignSurfaceTrimPartition {
    /// Stable slot of the face in the state before the trim.
    pub(crate) face_slot: i64,
    /// Number of the pieces.
    pub(crate) piece_count: u32,
}

cadmpeg_core::named_optional_field!(
    deserialize_trim_partition,
    DesignSurfaceTrimPartition,
    "partition"
);

/// Exact auxiliary carrier of a `SurfaceTrim` operation.
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DesignSurfaceTrimOperationWire")]
pub(crate) struct DesignSurfaceTrimOperation {
    /// Globally unique deterministic identifier for this native carrier.
    pub(crate) id: String,
    /// Owning `SurfaceTrim` parameter-scope record index.
    pub(crate) scope_record_index: u32,
    /// The scope's record-timestamp table and the indexed record that follows it.
    pub(crate) chain_records: [DesignSurfaceTrimChainRecord; 2],
    /// Indexed record carrying the counted cell table.
    pub(crate) cell_table_record_index: u32,
    /// Byte offset of the cell-table primary header.
    cell_table_byte_offset: u64,
    /// Dynamic class tag of the cell-table primary frame.
    pub(crate) cell_table_class_tag: DesignClassTag,
    /// Bytes from the cell-table primary header to its paired header.
    cell_table_frame_length: u64,
    /// Dynamic class tag of the cell-table paired frame.
    pub(crate) cell_table_paired_class_tag: DesignClassTag,
    /// Byte offset of the cell-table paired header.
    cell_table_paired_byte_offset: u64,
    /// Byte offset of the cell-table count.
    cell_count_offset: u64,
    /// Ordered cell-table entries.
    cell_entries: NonEmptyVec<DesignSurfaceTrimCellEntry>,
    /// Trailing value that bounds every entry value.
    pub(crate) trailing_value: u32,
    /// Byte offset of `trailing_value`.
    pub(crate) trailing_value_offset: u64,
    /// Byte offset of the zero value after `trailing_value`.
    pub(crate) trailing_zero_offset: u64,
    /// Pieces that the operation removes, in region and list order.
    pub(crate) removed_pieces: Vec<DesignSurfaceTrimPiece>,
}

#[cfg(test)]
thread_local! {
    static SURFACE_TRIM_OPERATION_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Clone for DesignSurfaceTrimOperation {
    fn clone(&self) -> Self {
        #[cfg(test)]
        SURFACE_TRIM_OPERATION_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        Self {
            id: self.id.clone(),
            scope_record_index: self.scope_record_index,
            chain_records: self.chain_records.clone(),
            cell_table_record_index: self.cell_table_record_index,
            cell_table_byte_offset: self.cell_table_byte_offset,
            cell_table_class_tag: self.cell_table_class_tag.clone(),
            cell_table_frame_length: self.cell_table_frame_length,
            cell_table_paired_class_tag: self.cell_table_paired_class_tag.clone(),
            cell_table_paired_byte_offset: self.cell_table_paired_byte_offset,
            cell_count_offset: self.cell_count_offset,
            cell_entries: self.cell_entries.clone(),
            trailing_value: self.trailing_value,
            trailing_value_offset: self.trailing_value_offset,
            trailing_zero_offset: self.trailing_zero_offset,
            removed_pieces: self.removed_pieces.clone(),
        }
    }
}

#[derive(Serialize)]
struct DesignSurfaceTrimOperationRef<'a> {
    id: &'a str,
    scope_record_index: u32,
    chain_records: &'a [DesignSurfaceTrimChainRecord; 2],
    cell_table_record_index: u32,
    cell_table_byte_offset: u64,
    cell_table_class_tag: &'a str,
    cell_table_frame_length: u64,
    cell_table_paired_class_tag: &'a str,
    cell_table_paired_byte_offset: u64,
    cell_count_offset: u64,
    cell_entries: &'a [DesignSurfaceTrimCellEntry],
    trailing_value: u32,
    trailing_value_offset: u64,
    trailing_zero_offset: u64,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    removed_pieces: &'a [DesignSurfaceTrimPiece],
}

impl Serialize for DesignSurfaceTrimOperation {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DesignSurfaceTrimOperationRef {
            id: &self.id,
            scope_record_index: self.scope_record_index,
            chain_records: &self.chain_records,
            cell_table_record_index: self.cell_table_record_index,
            cell_table_byte_offset: self.cell_table_byte_offset,
            cell_table_class_tag: self.cell_table_class_tag.as_str(),
            cell_table_frame_length: self.cell_table_frame_length,
            cell_table_paired_class_tag: self.cell_table_paired_class_tag.as_str(),
            cell_table_paired_byte_offset: self.cell_table_paired_byte_offset,
            cell_count_offset: self.cell_count_offset,
            cell_entries: self.cell_entries.as_slice(),
            trailing_value: self.trailing_value,
            trailing_value_offset: self.trailing_value_offset,
            trailing_zero_offset: self.trailing_zero_offset,
            removed_pieces: &self.removed_pieces,
        }
        .serialize(serializer)
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct DesignSurfaceTrimOperationWire {
    /// Globally unique deterministic identifier for this native carrier.
    pub(crate) id: String,
    /// Owning `SurfaceTrim` parameter-scope record index.
    pub(crate) scope_record_index: u32,
    /// The scope's record-timestamp table and the indexed record that follows it.
    pub(crate) chain_records: [DesignSurfaceTrimChainRecord; 2],
    /// Indexed record carrying the counted cell table.
    pub(crate) cell_table_record_index: u32,
    /// Byte offset of the cell-table primary header.
    pub(crate) cell_table_byte_offset: u64,
    /// Dynamic class tag of the cell-table primary frame.
    pub(crate) cell_table_class_tag: DesignClassTag,
    /// Bytes from the cell-table primary header to its paired header.
    pub(crate) cell_table_frame_length: u64,
    /// Dynamic class tag of the cell-table paired frame.
    pub(crate) cell_table_paired_class_tag: DesignClassTag,
    /// Byte offset of the cell-table paired header.
    pub(crate) cell_table_paired_byte_offset: u64,
    /// Byte offset of the cell-table count.
    pub(crate) cell_count_offset: u64,
    /// Ordered cell-table entries.
    pub(crate) cell_entries: Vec<DesignSurfaceTrimCellEntry>,
    /// Trailing value that bounds every entry value.
    pub(crate) trailing_value: u32,
    /// Byte offset of `trailing_value`.
    pub(crate) trailing_value_offset: u64,
    /// Byte offset of the zero value after `trailing_value`.
    pub(crate) trailing_zero_offset: u64,
    /// Pieces that the operation removes, in region and list order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) removed_pieces: Vec<DesignSurfaceTrimPiece>,
}

impl TryFrom<DesignSurfaceTrimOperationWire> for DesignSurfaceTrimOperation {
    type Error = &'static str;
    fn try_from(wire: DesignSurfaceTrimOperationWire) -> Result<Self, Self::Error> {
        let cell_entries =
            NonEmptyVec::new(wire.cell_entries).ok_or("cell_entries must not be empty")?;
        Ok(Self {
            id: wire.id,
            scope_record_index: wire.scope_record_index,
            chain_records: wire.chain_records,
            cell_table_record_index: wire.cell_table_record_index,
            cell_table_byte_offset: wire.cell_table_byte_offset,
            cell_table_class_tag: wire.cell_table_class_tag,
            cell_table_frame_length: wire.cell_table_frame_length,
            cell_table_paired_class_tag: wire.cell_table_paired_class_tag,
            cell_table_paired_byte_offset: wire.cell_table_paired_byte_offset,
            cell_count_offset: wire.cell_count_offset,
            cell_entries,
            trailing_value: wire.trailing_value,
            trailing_value_offset: wire.trailing_value_offset,
            trailing_zero_offset: wire.trailing_zero_offset,
            removed_pieces: wire.removed_pieces,
        })
    }
}

#[cfg(test)]
impl From<DesignSurfaceTrimOperation> for DesignSurfaceTrimOperationWire {
    fn from(value: DesignSurfaceTrimOperation) -> Self {
        Self {
            id: value.id,
            scope_record_index: value.scope_record_index,
            chain_records: value.chain_records,
            cell_table_record_index: value.cell_table_record_index,
            cell_table_byte_offset: value.cell_table_byte_offset,
            cell_table_class_tag: value.cell_table_class_tag,
            cell_table_frame_length: value.cell_table_frame_length,
            cell_table_paired_class_tag: value.cell_table_paired_class_tag,
            cell_table_paired_byte_offset: value.cell_table_paired_byte_offset,
            cell_count_offset: value.cell_count_offset,
            cell_entries: value.cell_entries.into_vec(),
            trailing_value: value.trailing_value,
            trailing_value_offset: value.trailing_value_offset,
            trailing_zero_offset: value.trailing_zero_offset,
            removed_pieces: value.removed_pieces,
        }
    }
}

#[cfg(test)]
impl DesignSurfaceTrimOperation {
    pub(crate) fn cell_entries(&self) -> &[DesignSurfaceTrimCellEntry] {
        self.cell_entries.as_slice()
    }
}

/// Ruled type of a `SurfaceRuled` operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignRuledSurfaceMethod {
    /// Generate ruled strips tangent to the support faces.
    Tangent,
    /// Generate ruled strips normal to the support faces.
    Normal,
    /// Generate ruled strips along an explicitly selected direction.
    Direction,
}

/// Corner law encoded by a `SurfaceRuled` operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignRuledSurfaceCorner {
    /// Round adjacent ruled strips through a common corner.
    Rounded,
    /// Intersect adjacent ruled strips at a miter.
    Mitered,
}

/// Fixed construction carried by a `SurfaceRuled` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignRuledSurfaceOperation {
    /// Property-block presence byte of the scope header.
    pub(crate) property_flag: u8,
    /// Whether the scope header stores a property block, which is empty.
    pub(crate) property_block: bool,
    /// Ruled type.
    pub(crate) method: DesignRuledSurfaceMethod,
    /// Byte offset of the ruled-type u32.
    pub(crate) method_offset: u64,
    /// Corner construction law.
    pub(crate) corner: DesignRuledSurfaceCorner,
    /// Byte offset of the mitered-corner Boolean.
    pub(crate) corner_offset: u64,
    /// Whether the opposite incident face supplies the angle reference.
    pub(crate) alternate_face: bool,
    /// Byte offset of the alternate-face Boolean.
    pub(crate) alternate_face_offset: u64,
    /// Referenced ruled-angle parameter owner.
    pub(crate) angle_owner_record_index: u32,
    /// Referenced ruled-distance parameter owner.
    pub(crate) distance_owner_record_index: u32,
    /// Ordered role-`0x08` edge-group records.
    pub(crate) edge_group_record_indices: Vec<u32>,
    /// Ordered auxiliary selection records between the edge-group runs.
    pub(crate) auxiliary_record_indices: Vec<u32>,
    /// Ordered selection inputs: an edge group that repeats the first boundary
    /// edge, then the direction carrier of a `Direction` operation.
    pub(crate) input_record_indices: Vec<u32>,
    /// The GUID after the reference runs, when it is not the null GUID.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_ruled_entity_guid"
    )]
    pub(crate) entity_guid: Option<DesignRelaxedGuidText>,
    /// Solved direction of a `Direction` operation.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_ruled_direction"
    )]
    pub(crate) direction: Option<DesignRuledSurfaceDirection>,
}

impl DesignRuledSurfaceOperation {
    /// Offset of the controls from the primary indexed header: the end of the
    /// scope header.
    pub(crate) fn controls_offset(&self) -> usize {
        let property_block = if self.property_block { 4 } else { 0 };
        crate::layout::surface_ruled_scope_header::LEN + property_block
    }

    /// Whether the scope header is one that the decoder reads: only presence
    /// byte `0` can omit the property block.
    pub(crate) fn header_holds(&self) -> bool {
        self.property_block || self.property_flag == 0
    }

    /// Whether the scope reference table `members` starts with the distance
    /// owner and the angle owner and holds every edge group and selection
    /// input, of which there is at least one edge group.
    pub(crate) fn references_hold(&self, members: &[u32]) -> bool {
        members.first() == Some(&self.distance_owner_record_index)
            && members.get(1) == Some(&self.angle_owner_record_index)
            && !self.edge_group_record_indices.is_empty()
            && self
                .edge_group_record_indices
                .iter()
                .chain(&self.input_record_indices)
                .all(|record_index| members.contains(record_index))
    }

    /// Whether every boundary group is an edge group.
    pub(crate) fn boundary_groups_hold<'a>(
        &self,
        group: impl Fn(u32) -> Option<&'a DesignConstructionOperandGroup>,
        edge: impl Fn(u32) -> Option<&'a DesignEdgeOperand>,
    ) -> bool {
        self.edge_group_record_indices
            .iter()
            .all(|record| group(*record).is_some_and(|group| is_edge_group(group, &edge)))
    }

    /// What the selection inputs store in place of their form: an edge group
    /// whose one member repeats the edge recipe of the first ruled edge, then
    /// the carrier of the solved direction, once and last.
    pub(crate) fn input_deviation<'a>(
        &self,
        group: impl Fn(u32) -> Option<&'a DesignConstructionOperandGroup>,
        edge: impl Fn(u32) -> Option<&'a DesignEdgeOperand>,
    ) -> Option<RuledInputDeviation> {
        let carrier = self
            .direction
            .as_ref()
            .map(|direction| direction.carrier_record_index);
        let first = self.input_record_indices.first().copied();
        if first.is_none() || first == carrier {
            return Some(RuledInputDeviation::NoRepeatedEdge);
        }
        let recipe = |record| {
            edge(record).map(|operand| (&operand.recipe_prefix_bytes, &operand.recipe_program))
        };
        let repeats_first_edge = |input| {
            let ruled = self
                .edge_group_record_indices
                .first()
                .and_then(|record| group(*record))
                .and_then(|ruled| ruled.members().first())
                .and_then(|member| recipe(member.value));
            group(input).is_some_and(|input| match input.members() {
                [member] => {
                    is_edge_group(input, &edge) && ruled.is_some() && recipe(member.value) == ruled
                }
                _ => false,
            })
        };
        let unexplained = self
            .input_record_indices
            .iter()
            .enumerate()
            .filter(|(ordinal, input)| {
                let last = ordinal + 1 == self.input_record_indices.len();
                let direction = last && Some(**input) == carrier;
                let repeated = *ordinal == 0 && repeats_first_edge(**input);
                !(direction || repeated)
            })
            .count();
        (unexplained != 0).then_some(RuledInputDeviation::Unexplained(unexplained))
    }
}

/// Whether `group` has the role of an edge group and only members that `edge`
/// gives an edge recipe.
fn is_edge_group<'a>(
    group: &DesignConstructionOperandGroup,
    edge: impl Fn(u32) -> Option<&'a DesignEdgeOperand>,
) -> bool {
    group.role() == DesignOperandRole::BODIES_B
        && !group.members().is_empty()
        && group
            .members()
            .iter()
            .all(|member| edge(member.value).is_some())
}

/// A selection-input run of a `SurfaceRuled` operation without its usual form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuledInputDeviation {
    /// No input stands in the place of the repeated first ruled edge.
    NoRepeatedEdge,
    /// The number of inputs that are neither that edge nor the direction.
    Unexplained(usize),
}

cadmpeg_core::named_optional_field!(
    deserialize_ruled_entity_guid,
    DesignRelaxedGuidText,
    "entity_guid"
);

cadmpeg_core::named_optional_field!(
    deserialize_ruled_direction,
    DesignRuledSurfaceDirection,
    "direction"
);

cadmpeg_core::named_optional_field!(
    deserialize_direction_selection,
    DesignWorkPlaneInputSelection,
    "selection"
);

/// Direction of a `SurfaceRuled` operation, read from its carrier record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignRuledSurfaceDirection {
    /// Point-direction record that stores the vector.
    pub(crate) carrier_record_index: u32,
    /// Selection record that the carrier names as its input.
    pub(crate) selector_record_index: u32,
    /// Direction vector as stored, in `frame`.
    pub(crate) vector: [FiniteReal; 3],
    /// Frame of the vector.
    #[serde(default, skip_serializing_if = "crate::history_records::is_default")]
    pub(crate) frame: DesignDirectionFrame,
    /// Selection record of the direction, when it stores one persistent identity
    /// alone.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_direction_selection"
    )]
    pub(crate) selection: Option<DesignWorkPlaneInputSelection>,
}

impl DesignRuledSurfaceDirection {
    /// Whether a registered type is that of a direction carrier: a version-4
    /// point-direction record.
    pub(crate) fn carrier_type_holds(type_guid: &str, version: u32) -> bool {
        type_guid.eq_ignore_ascii_case(POINT_DIRECTION_TYPE_GUID) && version == 4
    }
}

/// Boundary condition a `SurfacePatch` component imposes against its adjacent
/// face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignPatchContinuity {
    /// Positional continuity only.
    Connected,
    /// First-derivative continuity.
    Tangent,
    /// Second-derivative continuity.
    Curvature,
    /// A serialized value whose continuity meaning is not settled.
    Unknown(u32),
}

impl DesignPatchContinuity {
    /// Decode the serialized continuity ordinal without discarding unknown values.
    #[must_use]
    pub(crate) fn from_code(code: u32) -> Self {
        match code {
            0 => Self::Connected,
            1 => Self::Tangent,
            2 => Self::Curvature,
            code => Self::Unknown(code),
        }
    }
}

/// Versioned whole-surface normal state, independent of boundary-side ordinals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DesignSurfacePatchNormalState {
    Explicit {
        reversed: crate::records::identity::Located<bool>,
    },
    Unsupported,
}

/// Boundary settings and whole-surface normal state of one `SurfacePatch`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DesignSurfacePatchScope {
    pub(crate) boundaries: Vec<DesignSurfacePatchBoundary>,
    pub(crate) normal: Option<DesignSurfacePatchNormalState>,
    pub(crate) selection: Option<DesignSurfacePatchSelection>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignSurfacePatchSelection {
    pub(crate) settings: Vec<u32>,
    pub(crate) interior_groups: Vec<u32>,
    pub(crate) tool_body: u32,
}

/// Settings a `SurfacePatch` scope carries for one boundary component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignSurfacePatchBoundary {
    /// Position of the settings record in the scope's ordered reference table.
    pub(crate) scope_reference_ordinal: u32,
    /// Indexed settings-record identity.
    pub(crate) record_index: u32,
    /// Source `IsSeedSel` flag.
    pub(crate) is_seed_selection: bool,
    /// Boundary condition this component imposes against its adjacent face.
    pub(crate) continuity: DesignPatchContinuity,
    /// Source `PatchFlip` ordinal. Retained without a neutral meaning.
    pub(crate) flip: u32,
    /// Raw continuity weight; `-1.0` selects effective `0.5` for G1/G2 and G0 ignores it.
    pub(crate) scale: FiniteReal,
    /// Indexed record the `rPatchModelRef` reference names: this boundary
    /// component's model reference.
    pub(crate) model_reference: u32,
}

/// Geometric law used to extend a surface boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceExtension {
    Unresolved,
    /// Continue the source surface parameterization.
    Natural,
    /// Extend boundary tangents as ruled linear strips.
    Linear,
    /// Extend boundary faces perpendicular to the source faces.
    Perpendicular,
}

#[cfg(test)]
mod tests {
    use super::{
        DesignSurfaceTrimCellEntry, DesignSurfaceTrimChainRecord, DesignSurfaceTrimOperation,
        DesignSurfaceTrimOperationWire, SURFACE_TRIM_OPERATION_CLONE_COUNT,
    };
    use cadmpeg_core::serde_erase::json;

    fn record(count: u32) -> DesignSurfaceTrimOperation {
        let cell_entries = (0..count)
            .map(|ordinal| DesignSurfaceTrimCellEntry {
                record_index: 10 + ordinal,
                record_reference_offset: 100 + u64::from(ordinal) * 8,
                ordinal: u64::from(ordinal) + 1,
                ordinal_offset: 104 + u64::from(ordinal) * 8,
            })
            .collect();
        DesignSurfaceTrimOperation::try_from(DesignSurfaceTrimOperationWire {
            id: "f3d:native:surface-trim-operation#0".into(),
            scope_record_index: 1,
            chain_records: std::array::from_fn(|index| DesignSurfaceTrimChainRecord {
                record_index: 4 + u32::try_from(index).unwrap(),
                byte_offset: 40 + u64::try_from(index).unwrap() * 10,
                class_tag: "300".to_owned().try_into().unwrap(),
                frame_length: 10,
            }),
            cell_table_record_index: 6,
            cell_table_byte_offset: 60,
            cell_table_class_tag: "301".to_owned().try_into().unwrap(),
            cell_table_frame_length: 20,
            cell_table_paired_class_tag: "302".to_owned().try_into().unwrap(),
            cell_table_paired_byte_offset: 80,
            cell_count_offset: 90,
            cell_entries,
            trailing_value: 10,
            trailing_value_offset: 110,
            trailing_zero_offset: 114,
            removed_pieces: Vec::new(),
        })
        .unwrap()
    }

    #[test]
    fn surface_trim_operation_borrowed_wire_matches_owned_wire_bytes() {
        for operation in [record(1), record(2)] {
            let owned = DesignSurfaceTrimOperationWire::from(operation.clone());
            assert_eq!(
                json::to_vec(&operation).unwrap(),
                json::to_vec(&owned).unwrap()
            );
        }
    }

    #[test]
    fn surface_trim_operation_native_retained_limit_refuses_before_clone() {
        let operation = record(2);
        crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
            &operation,
            "design_surface_trim_operations",
            &SURFACE_TRIM_OPERATION_CLONE_COUNT,
        );
    }
}

mod identity_rewrite;
