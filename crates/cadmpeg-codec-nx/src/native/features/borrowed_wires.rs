// SPDX-License-Identifier: Apache-2.0
//! Borrowed native wires for feature references and derived membership columns.

use cadmpeg_ir::native::bytes::NativeBytes;

use serde::ser::{SerializeMap, SerializeSeq};
use serde::Serialize;

use super::{
    ColumnIndexRowKind, FeatureBlockConstruction, FeatureBlockDimensions, FeatureBooleanOperation,
    FeatureDatumCsysConstruction, FeatureDatumCsysDescriptor, FeatureExtrudeConstructionProfile,
    FeatureExtrudePayloadHeader, FeatureInputBlockIdentityGroup, FeatureInputColumnTarget,
    FeatureInputColumnTargetRow, FeatureOperationBodyMember, FeatureOperationBodyOperand,
    FeatureOperationObjectReference, FeatureParameterUse, FeaturePayloadScalar,
    FeatureScalarPayload, FeatureSketchConstructionInputs, FeatureSketchPayloadScalarLane,
    FeatureSketchPointUse, OffsetStoreNamedPoint,
};
use crate::om::compact::CompactIndexAtom;
use crate::om::reference_index::PayloadIndexToken;
use crate::om::scalar_run::{FramedScalarRun, ScalarFrame};
use cadmpeg_core::iter_wire::IterWire;
use serde::Deserialize;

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

/// Borrowed reference-member slice serialized as ordinal-indexed `ReferenceView` entries.
pub(super) struct ReferenceMembersView<'a, F> {
    pub(super) members: &'a [(PayloadIndexToken, Option<String>)],
    pub(super) offsets: F,
}

impl<F, I> Serialize for ReferenceMembersView<'_, F>
where
    F: Fn() -> I,
    I: Iterator<Item = u64>,
{
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_references(
            serializer,
            self.members.len(),
            self.members
                .iter()
                .zip((self.offsets)())
                .map(|((token, data_block), offset)| (token, data_block.as_deref(), offset)),
        )
    }
}

pub(super) fn serialize_feature_header<M: SerializeMap>(
    wire: &mut M,
    id: &str,
    operation_label: &str,
) -> Result<(), M::Error> {
    wire.serialize_entry("id", id)?;
    wire.serialize_entry("operation_label", operation_label)
}

pub(in crate::native) fn serialize_column<'a, M, T, V>(
    wire: &mut M,
    key: &str,
    items: impl IntoIterator<Item = &'a T, IntoIter: Clone>,
    map: impl Fn(&'a T) -> V + Clone,
) -> Result<(), M::Error>
where
    M: SerializeMap,
    T: 'a,
    V: Serialize,
{
    wire.serialize_entry(key, &IterWire(items.into_iter().map(map)))
}

pub(in crate::native) fn serialize_token_pair<M: SerializeMap, V: Serialize>(
    wire: &mut M,
    value_key: &str,
    raw_key: &str,
    value: V,
    raw: &[u8],
) -> Result<(), M::Error> {
    wire.serialize_entry(value_key, &value)?;
    wire.serialize_entry(raw_key, &NativeBytes::from(raw))
}

/// The value and raw bytes of one compact index.
pub(in crate::native) fn serialize_compact_index<M: SerializeMap>(
    wire: &mut M,
    value_key: &str,
    raw_key: &str,
    atom: CompactIndexAtom,
) -> Result<(), M::Error> {
    serialize_token_pair(wire, value_key, raw_key, atom.value(), atom.raw())
}

pub(in crate::native) fn serialize_located_tokens<'a, M, I, V, R>(
    wire: &mut M,
    (values_key, raw_key, blocks_key, offsets_key): (&str, &str, Option<&str>, Option<&str>),
    entries: I,
) -> Result<(), M::Error>
where
    M: SerializeMap,
    I: Iterator<Item = (V, R, Option<&'a str>, u64)> + Clone,
    V: Serialize,
    R: Serialize,
{
    wire.serialize_entry(values_key, &IterWire(entries.clone().map(|(v, _, _, _)| v)))?;
    wire.serialize_entry(raw_key, &IterWire(entries.clone().map(|(_, r, _, _)| r)))?;
    if let Some(key) = blocks_key {
        wire.serialize_entry(key, &IterWire(entries.clone().map(|(_, _, b, _)| b)))?;
    }
    if let Some(key) = offsets_key {
        wire.serialize_entry(key, &IterWire(entries.map(|(_, _, _, o)| o)))?;
    }
    Ok(())
}

/// The header, owning payload and ordinal of one payload scalar record.
pub(super) fn serialize_payload_owner<M: SerializeMap>(
    wire: &mut M,
    (id, operation_label, payload_key, payload_id, ordinal): (&str, &str, &str, &str, u32),
) -> Result<(), M::Error> {
    serialize_feature_header(wire, id, operation_label)?;
    wire.serialize_entry(payload_key, payload_id)?;
    wire.serialize_entry("ordinal", &ordinal)
}

pub(super) fn serialize_payload_scalar_lane<M, F, V, R>(
    wire: &mut M,
    (id, operation_label, payload_key, payload_id, ordinal): (&str, &str, &str, &str, u32),
    extra: impl FnOnce(&mut M) -> Result<(), M::Error>,
    (lane, source_offset): (&FramedScalarRun<F, u64>, u64),
    value: impl Fn(&F::Atom) -> V + Clone,
    raw: impl Fn(&F::Atom) -> R + Clone,
) -> Result<(), M::Error>
where
    M: SerializeMap,
    F: ScalarFrame,
    V: Serialize,
    R: Serialize,
{
    serialize_payload_owner(
        wire,
        (id, operation_label, payload_key, payload_id, ordinal),
    )?;
    extra(wire)?;
    serialize_scalar_lane(wire, lane, source_offset, value, raw)
}

/// Shared owned wire shape for `FramedScalarRun<ConstructionBinary64Frame, u64>` lanes.
#[derive(Serialize, Deserialize)]
pub(super) struct Binary64LaneWire {
    pub(super) values: Vec<f64>,
    pub(super) raw_values: Vec<NativeBytes<[u8; 8]>>,
    pub(super) payload_offset: u64,
    pub(super) value_payload_offsets: Vec<u64>,
    pub(super) source_offset: u64,
    pub(super) value_source_offsets: Vec<u64>,
}

impl Binary64LaneWire {
    #[cfg(test)]
    pub(super) fn from_lane(
        lane: &FramedScalarRun<crate::om::discriminators::ConstructionBinary64Frame, u64>,
        source_offset: u64,
    ) -> Self {
        Self {
            values: lane.iter().map(|(_, atom, _)| atom.value().get()).collect(),
            raw_values: lane.iter().map(|(_, atom, _)| atom.raw().into()).collect(),
            payload_offset: lane.offset(),
            value_payload_offsets: lane.iter().map(|(offset, _, _)| offset).collect(),
            source_offset,
            value_source_offsets: lane.iter().map(|(_, _, source)| *source).collect(),
        }
    }

    pub(super) fn into_lane(
        self,
        err: &'static str,
    ) -> Result<
        (
            FramedScalarRun<crate::om::discriminators::ConstructionBinary64Frame, u64>,
            u64,
        ),
        String,
    > {
        let lane = super::binary64_lane_from_wire(
            self.values,
            self.raw_values,
            self.payload_offset,
            self.value_payload_offsets,
            self.value_source_offsets,
            err,
        )?;
        Ok((lane, self.source_offset))
    }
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

pub(super) fn serialize_scalar_columns<M, V, R, PV, SV>(
    wire: &mut M,
    values: V,
    raw_values: R,
    (payload_offset, value_payload_offsets): (u64, PV),
    (source_offset, value_source_offsets): (u64, SV),
) -> Result<(), M::Error>
where
    M: SerializeMap,
    V: Serialize,
    R: Serialize,
    PV: Serialize,
    SV: Serialize,
{
    wire.serialize_entry("values", &values)?;
    wire.serialize_entry("raw_values", &raw_values)?;
    wire.serialize_entry("payload_offset", &payload_offset)?;
    wire.serialize_entry("value_payload_offsets", &value_payload_offsets)?;
    wire.serialize_entry("source_offset", &source_offset)?;
    wire.serialize_entry("value_source_offsets", &value_source_offsets)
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
    serialize_scalar_columns(
        wire,
        IterWire(lane.iter().map(move |(_, atom, _)| value(atom))),
        IterWire(lane.iter().map(move |(_, atom, _)| raw(atom))),
        (
            lane.offset(),
            IterWire(lane.iter().map(|(offset, _, _)| offset)),
        ),
        (
            source_offset,
            IterWire(lane.iter().map(|(_, _, source)| *source)),
        ),
    )
}

impl Serialize for FeatureOperationObjectReference {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("operation_record", &self.operation_record)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        if let Some(tag) = self.frame.kind().tag() {
            wire.serialize_entry("tag", &tag)?;
        }
        serialize_token_pair(
            &mut wire,
            "object_index",
            "raw_object_index",
            self.frame.object().value(),
            self.frame.object().raw(),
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

impl Serialize for FeatureInputBlockIdentityGroup {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("data_block", &self.data_block)?;
        serialize_column(&mut wire, "input_blocks", &self.members, |m| {
            m.input_block.as_str()
        })?;
        serialize_column(&mut wire, "operation_labels", &self.members, |m| {
            m.operation_label.as_str()
        })?;
        serialize_column(&mut wire, "input_slots", &self.members, |m| m.input_slot)?;
        serialize_column(&mut wire, "source_offsets", &self.members, |m| {
            m.source_offset
        })?;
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
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("expression", &self.expression)?;
        serialize_column(&mut wire, "bindings", &self.bindings, |b| {
            b.binding.as_str()
        })?;
        serialize_column(&mut wire, "source_offsets", &self.bindings, |b| {
            b.source_offset
        })?;
        wire.end()
    }
}

impl Serialize for FeatureDatumCsysConstruction {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("control", &self.frame.control())?;
        let offsets = self.frame.offsets();
        serialize_located_tokens(
            &mut wire,
            (
                "object_indices",
                "raw_object_indices",
                Some("data_blocks"),
                Some("source_offsets"),
            ),
            self.frame
                .members()
                .iter()
                .zip(offsets)
                .map(|((token, binding), offset)| {
                    (
                        token.value(),
                        NativeBytes::from(token.raw()),
                        Some(binding.as_str()),
                        offset,
                    )
                }),
        )?;
        wire.end()
    }
}

impl Serialize for FeatureDatumCsysDescriptor {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let descriptor = self.descriptor.descriptor();
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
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
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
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

fn serialize_construction_members<M: SerializeMap>(
    wire: &mut M,
    members: &[super::FeatureConstructionMember],
    terminal_reference: &str,
    terminal_data_block: &str,
) -> Result<(), M::Error> {
    serialize_column(wire, "member_references", members, |m| m.reference.as_str())?;
    serialize_column(wire, "member_data_blocks", members, |m| {
        m.data_block.as_str()
    })?;
    wire.serialize_entry("terminal_reference", terminal_reference)?;
    wire.serialize_entry("terminal_data_block", terminal_data_block)
}

impl Serialize for FeatureSketchConstructionInputs {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("sketch_record", &self.sketch_record)?;
        serialize_construction_members(
            &mut wire,
            &self.members,
            &self.terminal_reference,
            &self.terminal_data_block,
        )?;
        wire.end()
    }
}

impl Serialize for FeatureSketchPayloadScalarLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_payload_owner(
            &mut wire,
            (
                &self.id,
                &self.operation_label,
                "construction_payload",
                &self.construction_payload,
                self.ordinal,
            ),
        )?;
        wire.serialize_entry(
            "discriminator",
            &NativeBytes::from(self.lane.form().discriminator()),
        )?;
        let entries = || self.lane.iter();
        wire.serialize_entry(
            "values",
            &IterWire(entries().map(|(_, scalar, _)| scalar.value().get())),
        )?;
        wire.serialize_entry(
            "raw_values",
            &IterWire(entries().map(|(_, scalar, _)| NativeBytes::from(scalar.raw()))),
        )?;
        wire.serialize_entry(
            "value_payload_offsets",
            &IterWire(entries().map(|(offset, _, _)| offset)),
        )?;
        wire.serialize_entry("terminator_payload_offset", &self.lane.end())?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.serialize_entry(
            "value_source_offsets",
            &IterWire(entries().map(|(_, _, source)| *source)),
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
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        serialize_column(&mut wire, "sketch_references", &self.references, |r| {
            r.sketch_reference.as_str()
        })?;
        serialize_column(&mut wire, "block_uses", &self.references, |r| {
            r.block_use.as_str()
        })?;
        wire.serialize_entry("sketch_point_group", &self.sketch_point_group)?;
        wire.serialize_entry("named_point", &self.named_point)?;
        serialize_column(&mut wire, "source_offsets", &self.references, |r| {
            r.source_offset
        })?;
        wire.end()
    }
}

impl Serialize for FeatureExtrudePayloadHeader {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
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
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("body_reference_ordinal", &self.body_reference_ordinal)?;
        wire.serialize_entry("body_object_index", &self.body_object_index)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        serialize_token_pair(
            &mut wire,
            "member_index",
            "raw_member_index",
            self.member.atom.value(),
            self.member.atom.raw(),
        )?;
        wire.serialize_entry("source_offset", &self.member.offset)?;
        wire.end()
    }
}

impl Serialize for FeatureOperationBodyOperand {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("body_object_index", &self.body_object_index)?;
        wire.serialize_entry("body_reference_ordinal", &self.body_reference_ordinal)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        serialize_token_pair(
            &mut wire,
            "operand_object_index",
            "raw_operand_object_index",
            self.operand.atom.value(),
            self.operand.atom.raw(),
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
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        serialize_column(&mut wire, "object_indices", &self.references, |r| {
            r.object_index
        })?;
        serialize_column(&mut wire, "data_blocks", &self.references, |r| {
            r.data_block.as_str()
        })?;
        serialize_column(&mut wire, "profile_source_offsets", &self.references, |r| {
            r.profile_source_offset
        })?;
        serialize_column(&mut wire, "witness_source_offsets", &self.references, |r| {
            r.witness_source_offset
        })?;
        wire.end()
    }
}

impl Serialize for FeatureBlockConstruction {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("control", &self.control)?;
        serialize_construction_members(
            &mut wire,
            &self.members,
            &self.terminal_reference,
            &self.terminal_data_block,
        )?;
        wire.end()
    }
}

impl Serialize for FeatureBlockDimensions {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("construction", &self.construction)?;
        wire.serialize_entry("anchor_bindings", &self.anchor_bindings)?;
        serialize_column(&mut wire, "declarations", &self.dimensions, |d| {
            d.declaration.as_str()
        })?;
        serialize_column(&mut wire, "expressions", &self.dimensions, |d| {
            d.expression.as_str()
        })?;
        serialize_column(&mut wire, "values", &self.dimensions, |d| d.value)?;
        wire.end()
    }
}

impl Serialize for FeatureBooleanOperation {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("kind", &self.kind)?;
        serialize_token_pair(
            &mut wire,
            "target_object_index",
            "raw_target_object_index",
            self.target.token.value(),
            self.target.token.raw(),
        )?;
        wire.serialize_entry("target_source_offset", &self.target.offset)?;
        serialize_located_tokens(
            &mut wire,
            (
                "tool_object_indices",
                "raw_tool_object_indices",
                None,
                Some("tool_source_offsets"),
            ),
            self.tools.iter().map(|tool| {
                (
                    tool.token.value(),
                    NativeBytes::from(tool.token.raw()),
                    None,
                    tool.offset,
                )
            }),
        )?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.end()
    }
}
