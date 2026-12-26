// SPDX-License-Identifier: Apache-2.0
//! Borrowed native wires for feature references and derived membership columns.

use cadmpeg_ir::native::bytes::NativeBytes;

use serde::ser::{SerializeMap, SerializeSeq};
use serde::Serialize;

use super::{
    ColumnIndexRowKind, FeatureBlockConstruction, FeatureBlockDimensions, FeatureBodyReference,
    FeatureBooleanOperation, FeatureDatumCsysConstruction, FeatureDatumCsysDescriptor,
    FeatureExtrudeConstructionProfile, FeatureExtrudePayloadHeader, FeatureInputBlockIdentityGroup,
    FeatureInputColumnTarget, FeatureInputColumnTargetRow, FeatureOperationBodyMember,
    FeatureOperationBodyOperand, FeatureOperationObjectReference, FeatureParameterUse,
    FeaturePayloadScalar, FeatureScalarPayload, FeatureSketchConstructionInputs,
    FeatureSketchPayloadScalarLane, FeatureSketchPointUse, OffsetStoreNamedPoint,
};
use crate::om::reference_index::PayloadIndexToken;
use crate::om::scalar_run::{FramedScalarRun, ScalarFrame};
use cadmpeg_core::iter_wire::IterWire;

/// One ordered payload reference with its resolved data block.
#[derive(Serialize)]
pub(super) struct ReferenceView<'a> {
    pub(super) ordinal: u32,
    #[serde(flatten)]
    pub(super) token: &'a PayloadIndexToken,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) data_block: Option<&'a str>,
    pub(super) source_offset: u64,
}

pub(super) fn serialize_references<'a, S: serde::Serializer>(
    serializer: S,
    len: usize,
    references: impl Iterator<Item = (&'a PayloadIndexToken, Option<&'a str>, u64)>,
) -> Result<S::Ok, S::Error> {
    let mut sequence = serializer.serialize_seq(Some(len))?;
    for (ordinal, (token, data_block, source_offset)) in references.enumerate() {
        sequence.serialize_element(&ReferenceView {
            ordinal: u32::try_from(ordinal).map_err(serde::ser::Error::custom)?,
            token,
            data_block,
            source_offset,
        })?;
    }
    sequence.end()
}

pub(super) fn serialize_scalar_lane<M, F, V, R>(
    wire: &mut M,
    lane: &FramedScalarRun<F, u64>,
    source_offset: u64,
    value: impl Fn(&F::Atom) -> V + Clone,
    raw: impl Fn(&F::Atom) -> R + Clone,
) -> Result<(), M::Error>
where
    M: SerializeMap,
    F: ScalarFrame,
    V: Serialize,
    R: Serialize,
{
    wire.serialize_entry(
        "values",
        &IterWire(lane.iter().map(move |(_, atom, _)| value(atom))),
    )?;
    wire.serialize_entry(
        "raw_values",
        &IterWire(lane.iter().map(move |(_, atom, _)| raw(atom))),
    )?;
    wire.serialize_entry("payload_offset", &lane.offset())?;
    wire.serialize_entry(
        "value_payload_offsets",
        &IterWire(lane.iter().map(|(offset, _, _)| offset)),
    )?;
    wire.serialize_entry("source_offset", &source_offset)?;
    wire.serialize_entry(
        "value_source_offsets",
        &IterWire(lane.iter().map(|(_, _, source)| *source)),
    )
}

impl Serialize for FeatureOperationObjectReference {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("operation_record", &self.operation_record)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        if let Some(tag) = self.frame.kind().tag() {
            wire.serialize_entry("tag", &tag)?;
        }
        wire.serialize_entry("object_index", &self.frame.object().value())?;
        wire.serialize_entry(
            "raw_object_index",
            &NativeBytes::from(self.frame.object().raw()),
        )?;
        if let Some(data_block) = &self.data_block {
            wire.serialize_entry("data_block", data_block)?;
        }
        wire.serialize_entry("object_index_source_offset", &self.frame.object_offset())?;
        wire.serialize_entry("byte_len", &u64::from(self.frame.byte_len()))?;
        wire.serialize_entry("source_offset", &self.frame.offset())?;
        wire.end()
    }
}

impl Serialize for FeatureBodyReference {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        if let Some(ordinal) = self.ordinal {
            wire.serialize_entry("ordinal", &ordinal)?;
        }
        wire.serialize_entry("body_object_index", &self.body.value())?;
        wire.serialize_entry("raw_body_object_index", &NativeBytes::from(self.body.raw()))?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.end()
    }
}

impl Serialize for FeatureInputBlockIdentityGroup {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("data_block", &self.data_block)?;
        wire.serialize_entry(
            "input_blocks",
            &IterWire(
                self.members
                    .iter()
                    .map(|member| member.input_block.as_str()),
            ),
        )?;
        wire.serialize_entry(
            "operation_labels",
            &IterWire(
                self.members
                    .iter()
                    .map(|member| member.operation_label.as_str()),
            ),
        )?;
        wire.serialize_entry(
            "input_slots",
            &IterWire(self.members.iter().map(|member| member.input_slot)),
        )?;
        wire.serialize_entry(
            "source_offsets",
            &IterWire(self.members.iter().map(|member| member.source_offset)),
        )?;
        wire.end()
    }
}

impl Serialize for FeatureInputColumnTarget {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (kind, leading_index, leading_offset, discriminator, flag) = match self.row {
            FeatureInputColumnTargetRow::Linked {
                leading_index,
                leading_index_source_offset,
                discriminator,
                flag,
            } => (
                ColumnIndexRowKind::LinkedIndex,
                Some(leading_index),
                Some(leading_index_source_offset),
                Some(discriminator),
                Some(flag),
            ),
            FeatureInputColumnTargetRow::Target => {
                (ColumnIndexRowKind::TargetIndex, None, None, None, None)
            }
        };
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("input_block", &self.input_block)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("input_slot", &self.input_slot)?;
        wire.serialize_entry("column_row", &self.column_row)?;
        wire.serialize_entry("row_kind", &kind)?;
        if let Some(value) = leading_index {
            wire.serialize_entry("leading_index", &value)?;
        }
        if let Some(value) = leading_offset {
            wire.serialize_entry("leading_index_source_offset", &value)?;
        }
        if let Some(value) = discriminator {
            wire.serialize_entry("discriminator", &value)?;
        }
        wire.serialize_entry("field_indices", &self.field_indices)?;
        wire.serialize_entry("field_data_blocks", &self.field_data_blocks)?;
        wire.serialize_entry("field_source_offsets", &self.field_source_offsets)?;
        if let Some(value) = flag {
            wire.serialize_entry("flag", &value)?;
        }
        wire.serialize_entry("mode", &self.mode)?;
        wire.serialize_entry("column_table", &self.column_table)?;
        wire.serialize_entry("data_block", &self.data_block)?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.end()
    }
}

impl Serialize for FeatureParameterUse {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("expression", &self.expression)?;
        wire.serialize_entry(
            "bindings",
            &IterWire(self.bindings.iter().map(|binding| binding.binding.as_str())),
        )?;
        wire.serialize_entry(
            "source_offsets",
            &IterWire(self.bindings.iter().map(|binding| binding.source_offset)),
        )?;
        wire.end()
    }
}

impl Serialize for FeatureDatumCsysConstruction {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("control", &self.frame.control())?;
        wire.serialize_entry(
            "object_indices",
            &self
                .frame
                .members()
                .each_ref()
                .map(|(token, _)| token.value()),
        )?;
        wire.serialize_entry(
            "raw_object_indices",
            &self
                .frame
                .members()
                .each_ref()
                .map(|(token, _)| cadmpeg_ir::native::bytes::NativeBytes::from(token.raw())),
        )?;
        wire.serialize_entry(
            "data_blocks",
            &self.frame.members().each_ref().map(|(_, binding)| binding),
        )?;
        wire.serialize_entry("source_offsets", &self.frame.offsets())?;
        wire.end()
    }
}

impl Serialize for FeatureDatumCsysDescriptor {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let descriptor = self.descriptor.descriptor();
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("construction", &self.construction)?;
        wire.serialize_entry("reference_ordinal", &u8::from(self.reference_ordinal))?;
        wire.serialize_entry("data_block", &self.data_block)?;
        wire.serialize_entry("prefix", &NativeBytes::from(descriptor.prefix()))?;
        wire.serialize_entry("identity", descriptor.identity().as_str())?;
        wire.serialize_entry("suffix", &NativeBytes::from(descriptor.suffix()))?;
        wire.serialize_entry("source_offset", &self.descriptor.source_offset())?;
        wire.serialize_entry(
            "identity_source_offset",
            &self.descriptor.identity_source_offset(),
        )?;
        wire.end()
    }
}

impl Serialize for FeaturePayloadScalar {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        match &self.payload {
            FeatureScalarPayload::DatumCsys { datum_csys_payload } => {
                wire.serialize_entry("datum_csys_payload", datum_csys_payload)?;
            }
            FeatureScalarPayload::Construction {
                construction_payload,
            } => wire.serialize_entry("construction_payload", construction_payload)?,
        }
        wire.serialize_entry("ordinal", &self.ordinal)?;
        wire.serialize_entry("field_code", &self.field_code)?;
        wire.serialize_entry("value", &self.scalar.value().get())?;
        wire.serialize_entry("raw_value", &NativeBytes::from(self.scalar.raw()))?;
        wire.serialize_entry("payload_offset", &self.payload_offset)?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.end()
    }
}

impl Serialize for FeatureSketchConstructionInputs {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("sketch_record", &self.sketch_record)?;
        wire.serialize_entry(
            "member_references",
            &IterWire(self.members.iter().map(|member| member.reference.as_str())),
        )?;
        wire.serialize_entry(
            "member_data_blocks",
            &IterWire(self.members.iter().map(|member| member.data_block.as_str())),
        )?;
        wire.serialize_entry("terminal_reference", &self.terminal_reference)?;
        wire.serialize_entry("terminal_data_block", &self.terminal_data_block)?;
        wire.end()
    }
}

impl Serialize for FeatureSketchPayloadScalarLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("construction_payload", &self.construction_payload)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        wire.serialize_entry(
            "discriminator",
            &cadmpeg_ir::native::bytes::NativeBytes::from(self.lane.form().discriminator()),
        )?;
        wire.serialize_entry(
            "values",
            &IterWire(self.lane.iter().map(|(_, scalar, _)| scalar.value().get())),
        )?;
        wire.serialize_entry(
            "raw_values",
            &IterWire(
                self.lane.iter().map(|(_, scalar, _)| {
                    cadmpeg_ir::native::bytes::NativeBytes::from(scalar.raw())
                }),
            ),
        )?;
        wire.serialize_entry(
            "value_payload_offsets",
            &IterWire(self.lane.iter().map(|(offset, _, _)| offset)),
        )?;
        wire.serialize_entry("terminator_payload_offset", &self.lane.end())?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.serialize_entry(
            "value_source_offsets",
            &IterWire(self.lane.iter().map(|(_, _, source)| *source)),
        )?;
        wire.serialize_entry("terminator_source_offset", &self.terminator_source_offset)?;
        wire.end()
    }
}

impl Serialize for OffsetStoreNamedPoint {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("name", &self.name)?;
        wire.serialize_entry("data_blocks", &self.data_blocks)?;
        wire.serialize_entry(
            "values",
            &self.values.map(|token| token.scalar.value().get()),
        )?;
        wire.serialize_entry(
            "raw_values",
            &self
                .values
                .map(|token| NativeBytes::from(token.scalar.raw())),
        )?;
        wire.serialize_entry(
            "value_source_offsets",
            &self.values.map(|token| token.source_offset),
        )?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.end()
    }
}

impl Serialize for FeatureSketchPointUse {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry(
            "sketch_references",
            &IterWire(
                self.references
                    .iter()
                    .map(|reference| reference.sketch_reference.as_str()),
            ),
        )?;
        wire.serialize_entry(
            "block_uses",
            &IterWire(
                self.references
                    .iter()
                    .map(|reference| reference.block_use.as_str()),
            ),
        )?;
        wire.serialize_entry("sketch_point_group", &self.sketch_point_group)?;
        wire.serialize_entry("named_point", &self.named_point)?;
        wire.serialize_entry(
            "source_offsets",
            &IterWire(
                self.references
                    .iter()
                    .map(|reference| reference.source_offset),
            ),
        )?;
        wire.end()
    }
}

impl Serialize for FeatureExtrudePayloadHeader {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("scalars", &self.scalars.map(|scalar| scalar.value().get()))?;
        wire.serialize_entry(
            "raw_scalars",
            &self.scalars.map(|scalar| NativeBytes::from(scalar.raw())),
        )?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.end()
    }
}

impl Serialize for FeatureOperationBodyMember {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("body_reference_ordinal", &self.body_reference_ordinal)?;
        wire.serialize_entry("body_object_index", &self.body_object_index)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        wire.serialize_entry("member_index", &self.member.atom.value())?;
        wire.serialize_entry(
            "raw_member_index",
            &NativeBytes::from(self.member.atom.raw()),
        )?;
        wire.serialize_entry("source_offset", &self.member.offset)?;
        wire.end()
    }
}

impl Serialize for FeatureOperationBodyOperand {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("body_object_index", &self.body_object_index)?;
        wire.serialize_entry("body_reference_ordinal", &self.body_reference_ordinal)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        wire.serialize_entry("operand_object_index", &self.operand.atom.value())?;
        wire.serialize_entry(
            "raw_operand_object_index",
            &NativeBytes::from(self.operand.atom.raw()),
        )?;
        if let Some(value) = &self.operand_data_block {
            wire.serialize_entry("operand_data_block", value)?;
        }
        if !self.segment_body_bindings.is_empty() {
            wire.serialize_entry("segment_body_bindings", &self.segment_body_bindings)?;
        }
        wire.serialize_entry("source_offset", &self.operand.offset)?;
        wire.end()
    }
}

impl Serialize for FeatureExtrudeConstructionProfile {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry(
            "object_indices",
            &IterWire(self.references.iter().map(|item| item.object_index)),
        )?;
        wire.serialize_entry(
            "data_blocks",
            &IterWire(self.references.iter().map(|item| item.data_block.as_str())),
        )?;
        wire.serialize_entry(
            "profile_source_offsets",
            &IterWire(
                self.references
                    .iter()
                    .map(|item| item.profile_source_offset),
            ),
        )?;
        wire.serialize_entry(
            "witness_source_offsets",
            &IterWire(
                self.references
                    .iter()
                    .map(|item| item.witness_source_offset),
            ),
        )?;
        wire.end()
    }
}

impl Serialize for FeatureBlockConstruction {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("control", &self.control)?;
        wire.serialize_entry(
            "member_references",
            &self
                .members
                .each_ref()
                .map(|member| member.reference.as_str()),
        )?;
        wire.serialize_entry(
            "member_data_blocks",
            &self
                .members
                .each_ref()
                .map(|member| member.data_block.as_str()),
        )?;
        wire.serialize_entry("terminal_reference", &self.terminal_reference)?;
        wire.serialize_entry("terminal_data_block", &self.terminal_data_block)?;
        wire.end()
    }
}

impl Serialize for FeatureBlockDimensions {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("construction", &self.construction)?;
        wire.serialize_entry("anchor_bindings", &self.anchor_bindings)?;
        wire.serialize_entry(
            "declarations",
            &self
                .dimensions
                .each_ref()
                .map(|dimension| dimension.declaration.as_str()),
        )?;
        wire.serialize_entry(
            "expressions",
            &self
                .dimensions
                .each_ref()
                .map(|dimension| dimension.expression.as_str()),
        )?;
        wire.serialize_entry(
            "values",
            &self.dimensions.each_ref().map(|dimension| dimension.value),
        )?;
        wire.end()
    }
}

impl Serialize for FeatureBooleanOperation {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("kind", &self.kind)?;
        wire.serialize_entry("target_object_index", &self.target.token.value())?;
        wire.serialize_entry(
            "raw_target_object_index",
            &NativeBytes::from(self.target.token.raw()),
        )?;
        wire.serialize_entry("target_source_offset", &self.target.offset)?;
        wire.serialize_entry(
            "tool_object_indices",
            &IterWire(self.tools.iter().map(|tool| tool.token.value())),
        )?;
        wire.serialize_entry(
            "raw_tool_object_indices",
            &IterWire(
                self.tools
                    .iter()
                    .map(|tool| cadmpeg_ir::native::bytes::NativeBytes::from(tool.token.raw())),
            ),
        )?;
        wire.serialize_entry(
            "tool_source_offsets",
            &IterWire(self.tools.iter().map(|tool| tool.offset)),
        )?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.end()
    }
}
