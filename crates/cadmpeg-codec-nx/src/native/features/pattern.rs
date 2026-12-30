// SPDX-License-Identifier: Apache-2.0
//! Pattern construction records and extraction.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;

use cadmpeg_ir::native::bytes::NativeBytes;

use crate::om::branch_items::BranchItems;
use crate::om::counted_pattern_references::CountedPatternReferences;
use crate::om::pattern_references::{PatternPayloadReferenceLayout, PatternReferences};
use crate::om::reference_index::PayloadIndexToken;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use crate::container::Container;

use super::borrowed_wires::Binary64LaneWire;
use super::payload_content::blocks_share_one_store;
use super::payload_content::FeaturePayloadContent;
use super::FeatureConstructionOwner;
use super::FeatureConstructionPayload;
use super::FeatureOperationLabel;
use super::FeaturePatternKind;
use crate::om::scalar_run::FramedScalarRun;
use serde::Deserialize;

use crate::om::discriminators::ConstructionBinary64Frame;
use crate::om::pattern::LocatedPatternInstance;
use crate::om::pattern::PatternAtom;
use crate::om::pattern::PatternInstance;
use crate::om::pattern::PatternRow;
use crate::om::pattern::PatternRows;
use crate::om::pattern::PatternScalarEncoding;
use crate::om::pattern::PatternTerminal;
use crate::om::pattern::PatternValue;
use crate::om::pattern::PatternWide;
use crate::om::pattern::PatternWideValues;
use cadmpeg_core::printable::PrintableString;
use serde::Serialize;
use std::num::NonZeroU8;

mod borrowed_wires;

use super::collect_operation_lanes;
use super::construction_payload_scalar_lanes;
use super::construction_printable_strings;
use super::format_feature_history_id;
use super::offset_data_block_bytes;

use super::construction_records::resolved_feature_payload_references;
use super::unique_offset_data_block_id;

/// Ordered construction reference carried by a bounded pattern payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::native) struct FeaturePatternReference {
    /// Globally unique pattern-reference identity.
    pub(in crate::native) id: String,
    /// Owning pattern operation label.
    pub(in crate::native) operation_label: String,
    /// Exact byte layout that framed the reference field.
    layout: PatternPayloadReferenceLayout,
    /// Zero-based non-null slot order in the exact reference field.
    pub(in crate::native) ordinal: u32,
    /// Checked index retaining the exact serialized token.
    #[serde(flatten)]
    pub(in crate::native) token: PayloadIndexToken,
    /// Unique target in the native `data_blocks` arena.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_data_block"
    )]
    pub(in crate::native) data_block: Option<String>,
    /// Absolute file offset of the width marker.
    source_offset: u64,
}

/// Exact counted reference lane carried by a bounded `Pattern Feature` payload.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "FeaturePatternCountedReferenceLaneWire")]
pub(in crate::native) struct FeaturePatternCountedReferenceLane {
    pub(in crate::native) id: String,
    pub(in crate::native) operation_label: String,
    references: CountedPatternReferences<Option<String>>,
}

#[derive(Serialize, Deserialize)]
struct FeaturePatternCountedReferenceLaneWire {
    /// Globally unique lane identity.
    id: String,
    /// Owning `Pattern Feature` operation label.
    operation_label: String,
    /// Serialized count including the implicit owner slot.
    #[serde(deserialize_with = "deserialize_reference_lane_count")]
    declared_count: usize,
    /// Ordered serialized object indices.
    object_indices: Vec<u32>,
    /// Exact variable-width object-index tokens in lane order.
    raw_object_indices: Vec<NativeBytes<Vec<u8>>>,
    /// Independently resolved offset-store blocks; unresolved entries are `None`.
    data_blocks: Vec<Option<String>>,
    /// Absolute source offset of the opening `01, count` field.
    source_offset: u64,
    /// Absolute source offsets of the object-index tokens.
    object_index_source_offsets: Vec<u64>,
}

#[cfg(test)]
impl From<FeaturePatternCountedReferenceLane> for FeaturePatternCountedReferenceLaneWire {
    fn from(value: FeaturePatternCountedReferenceLane) -> Self {
        Self {
            id: value.id,
            operation_label: value.operation_label,
            declared_count: usize::from(value.references.declared_count()),
            source_offset: value.references.offset(),
            object_indices: value
                .references
                .iter()
                .map(|(_, token, _)| token.value())
                .collect(),
            raw_object_indices: value
                .references
                .iter()
                .map(|(_, token, _)| token.raw().to_vec())
                .map(Into::into)
                .collect(),
            data_blocks: value
                .references
                .iter()
                .map(|(_, _, target)| target.clone())
                .collect(),
            object_index_source_offsets: value
                .references
                .iter()
                .map(|(offset, _, _)| offset)
                .collect(),
        }
    }
}

impl TryFrom<FeaturePatternCountedReferenceLaneWire> for FeaturePatternCountedReferenceLane {
    type Error = String;
    fn try_from(wire: FeaturePatternCountedReferenceLaneWire) -> Result<Self, Self::Error> {
        let count = wire.object_indices.len();
        if count.checked_add(1) != Some(wire.declared_count) {
            return Err(
                "declared_count must equal the reference count plus the implicit owner".into(),
            );
        }
        if wire.raw_object_indices.len() != count
            || wire.data_blocks.len() != count
            || wire.object_index_source_offsets.len() != count
        {
            return Err("object_indices, raw_object_indices, data_blocks, and object_index_source_offsets must have equal lengths".into());
        }
        let entries = wire
            .object_indices
            .into_iter()
            .zip(wire.raw_object_indices)
            .zip(wire.data_blocks)
            .map(|((value, raw), target)| {
                let token = PayloadIndexToken::from_wire(value, &raw)
                    .map_err(|error| format!("object_indices/raw_object_indices: {error}"))?;
                Ok((token, target))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let references = CountedPatternReferences::new(
            wire.source_offset,
            BranchItems::new(entries).map_err(|error| format!("declared_count: {error}"))?,
        )?;
        if references
            .iter()
            .map(|(offset, _, _)| offset)
            .ne(wire.object_index_source_offsets)
        {
            return Err(
                "object_index_source_offsets: must follow the counted reference frame".into(),
            );
        }
        Ok(Self {
            id: wire.id,
            operation_label: wire.operation_label,
            references,
        })
    }
}

/// Canonical printable string in a reconstructed pattern payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::native) struct FeaturePatternConstructionString {
    /// Globally unique string identity.
    pub(in crate::native) id: String,
    /// Owning `Pattern Feature` or `Pattern Geometry` operation label.
    pub(in crate::native) operation_label: String,
    /// Reconstructed pattern payload carrying the string.
    construction_payload: String,
    /// Zero-based string order within the payload.
    pub(in crate::native) ordinal: u32,
    /// Exact printable value.
    value: PrintableString<String>,
    /// Payload-relative offset of the `66 32 03` marker.
    payload_offset: u64,
    /// Absolute source offset of the marker.
    source_offset: u64,
}

/// Complete shifted-binary64 lane in a reconstructed pattern payload.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "FeaturePatternConstructionBinary64LaneWire")]
pub(in crate::native) struct FeaturePatternConstructionBinary64Lane {
    /// Globally unique lane identity.
    pub(in crate::native) id: String,
    /// Owning `Pattern Feature` or `Pattern Geometry` operation label.
    pub(in crate::native) operation_label: String,
    /// Reconstructed pattern payload carrying the lane.
    construction_payload: String,
    /// Zero-based lane order within the payload.
    pub(in crate::native) ordinal: u32,
    /// Framed scalar run with absolute source locations.
    lane: FramedScalarRun<ConstructionBinary64Frame, u64>,
    /// Absolute source offset of the fixed discriminator.
    source_offset: u64,
}

#[derive(Serialize, Deserialize)]
struct FeaturePatternConstructionBinary64LaneWire {
    /// Globally unique lane identity.
    id: String,
    /// Owning `Pattern Feature` or `Pattern Geometry` operation label.
    operation_label: String,
    /// Reconstructed pattern payload carrying the lane.
    construction_payload: String,
    /// Zero-based lane order within the payload.
    ordinal: u32,
    #[serde(flatten)]
    lane: Binary64LaneWire,
}

#[cfg(test)]
impl From<FeaturePatternConstructionBinary64Lane> for FeaturePatternConstructionBinary64LaneWire {
    fn from(record: FeaturePatternConstructionBinary64Lane) -> Self {
        Self {
            id: record.id,
            operation_label: record.operation_label,
            construction_payload: record.construction_payload,
            ordinal: record.ordinal,
            lane: Binary64LaneWire::from_lane(&record.lane, record.source_offset),
        }
    }
}

impl TryFrom<FeaturePatternConstructionBinary64LaneWire>
    for FeaturePatternConstructionBinary64Lane
{
    type Error = String;
    fn try_from(wire: FeaturePatternConstructionBinary64LaneWire) -> Result<Self, Self::Error> {
        let (lane, source_offset) = wire.lane.into_lane(
            "FeaturePatternConstructionBinary64Lane scalar columns must have equal lengths",
        )?;
        Ok(Self {
            id: wire.id,
            operation_label: wire.operation_label,
            construction_payload: wire.construction_payload,
            ordinal: wire.ordinal,
            lane,
            source_offset,
        })
    }
}

/// Byte layout selected by one exact pattern-transform lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum FeaturePatternTransformLayout {
    /// One shifted scalar per row and terminal mode `01`.
    ScalarRows,
    /// Four shifted binary64 values and one terminal value per row, with terminal mode `02`.
    WideRows,
}

/// Exact counted transform lane carried by a bounded pattern payload.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "FeaturePatternTransformLaneWire")]
pub(in crate::native) struct FeaturePatternTransformLane {
    pub(in crate::native) id: String,
    pub(in crate::native) operation_label: String,
    row_schema_index: NonZeroU8,
    rows: PatternRows<u64>,
    source_offset: u64,
}

#[derive(Serialize, Deserialize)]
struct FeaturePatternTransformLaneWire {
    /// Globally unique transform-lane identity.
    id: String,
    /// Owning `Pattern Feature` or `Pattern Geometry` operation label.
    operation_label: String,
    /// Schema index framing every row in the lane.
    row_schema_index: NonZeroU8,
    /// Row byte layout selected by the terminal mode.
    layout: FeaturePatternTransformLayout,
    /// Count equal to the explicit row count plus one.
    #[serde(deserialize_with = "deserialize_reference_lane_count")]
    declared_count: usize,
    /// Scalar encodings selected independently in row order.
    encodings: Vec<PatternScalarEncoding>,
    /// Ordered finite row scalars.
    values: Vec<f64>,
    /// Exact scalar encodings in row order.
    raw_values: Vec<NativeBytes<Vec<u8>>>,
    /// The place of the instance of each row in the grid of the pattern.
    places: Vec<[u32; 2]>,
    /// The number less one of the instance of each row.
    keys: Vec<u32>,
    /// Exact tokens of the two places and the key of each row.
    raw_instances: Vec<NativeBytes<Vec<u8>>>,
    /// Absolute source offset of the opening `01, count` field.
    source_offset: u64,
    /// Absolute source offsets of the scalar encodings.
    value_source_offsets: Vec<u64>,
    /// Absolute source offsets of the first place of each row.
    instance_source_offsets: Vec<u64>,
}

#[cfg(test)]
impl FeaturePatternTransformLaneWire {
    fn push_scalar(
        &mut self,
        encoding: PatternScalarEncoding,
        value: f64,
        raw: &[u8],
        source_offset: u64,
    ) {
        self.encodings.push(encoding);
        self.values.push(value);
        self.raw_values.push(raw.to_vec().into());
        self.value_source_offsets.push(source_offset);
    }

    fn push_instance(&mut self, end: LocatedPatternInstance<u64>) {
        self.places.push(end.instance.place());
        self.keys.push(end.instance.key());
        self.raw_instances.push(end.instance.raw().into());
        self.instance_source_offsets.push(end.offset);
    }
}

#[cfg(test)]
impl From<FeaturePatternTransformLane> for FeaturePatternTransformLaneWire {
    fn from(lane: FeaturePatternTransformLane) -> Self {
        let layout = match &lane.rows {
            PatternRows::Scalar(_) => FeaturePatternTransformLayout::ScalarRows,
            PatternRows::Wide(_) => FeaturePatternTransformLayout::WideRows,
        };
        let mut wire = Self {
            id: lane.id,
            operation_label: lane.operation_label,
            row_schema_index: lane.row_schema_index,
            layout,
            declared_count: usize::from(lane.rows.declared_count()),
            encodings: Vec::new(),
            values: Vec::new(),
            raw_values: Vec::new(),
            places: Vec::new(),
            keys: Vec::new(),
            raw_instances: Vec::new(),
            source_offset: lane.source_offset,
            value_source_offsets: Vec::new(),
            instance_source_offsets: Vec::new(),
        };
        match lane.rows {
            PatternRows::Scalar(rows) => {
                for row in rows.into_vec() {
                    let encoding = row.values.scalar.encoding();
                    wire.push_scalar(
                        encoding,
                        row.values.scalar.value().get(),
                        row.values.scalar.raw(),
                        row.values.offset,
                    );
                    wire.push_instance(row.end);
                }
            }
            PatternRows::Wide(rows) => {
                for row in rows.into_vec() {
                    for value in row.values.first {
                        wire.push_scalar(
                            PatternScalarEncoding::Binary64,
                            value.scalar.value().get(),
                            value.scalar.as_bytes(),
                            value.offset,
                        );
                    }
                    let terminal = row.values.terminal;
                    wire.push_scalar(
                        terminal.scalar.encoding(),
                        terminal.scalar.value().get(),
                        terminal.scalar.raw(),
                        terminal.offset,
                    );
                    wire.push_instance(row.end);
                }
            }
        }
        wire
    }
}

pub(super) trait PatternScalarAtom: Sized {
    fn read(raw: &[u8]) -> Option<Self>;
    fn encoding(&self) -> PatternScalarEncoding;
    fn raw(&self) -> &[u8];
    fn value(&self) -> f64;
}

impl PatternScalarAtom for PatternAtom {
    fn read(raw: &[u8]) -> Option<Self> {
        Self::read(raw)
    }
    fn encoding(&self) -> PatternScalarEncoding {
        (*self).encoding()
    }
    fn raw(&self) -> &[u8] {
        Self::raw(self)
    }
    fn value(&self) -> f64 {
        (*self).value().get()
    }
}

impl PatternScalarAtom for PatternWide {
    fn read(raw: &[u8]) -> Option<Self> {
        Self::read(raw)
    }
    fn encoding(&self) -> PatternScalarEncoding {
        PatternScalarEncoding::Binary64
    }
    fn raw(&self) -> &[u8] {
        Self::as_bytes(self)
    }
    fn value(&self) -> f64 {
        (*self).value().get()
    }
}

impl PatternScalarAtom for PatternTerminal {
    fn read(raw: &[u8]) -> Option<Self> {
        Self::read(raw)
    }
    fn encoding(&self) -> PatternScalarEncoding {
        (*self).encoding()
    }
    fn raw(&self) -> &[u8] {
        Self::raw(self)
    }
    fn value(&self) -> f64 {
        (*self).value().get()
    }
}

struct PatternScalarWire {
    encoding: PatternScalarEncoding,
    value: f64,
    raw: Vec<u8>,
    source_offset: u64,
}

impl PatternScalarWire {
    fn decode<A: PatternScalarAtom>(
        &self,
        read_err: &str,
        mismatch_err: &str,
    ) -> Result<PatternValue<A, u64>, String> {
        let scalar = A::read(&self.raw).ok_or(read_err)?;
        if self.encoding != scalar.encoding()
            || self.raw.len() != scalar.raw().len()
            || self.value != scalar.value()
        {
            return Err(mismatch_err.to_owned());
        }
        Ok(PatternValue {
            scalar,
            offset: self.source_offset,
        })
    }

    fn shifted(&self) -> Result<PatternValue<PatternAtom, u64>, String> {
        self.decode(
            "raw_values must contain pattern scalar atoms",
            "encodings and values must match each exact raw_values atom",
        )
    }

    fn binary64(&self) -> Result<PatternValue<PatternWide, u64>, String> {
        if self.encoding != PatternScalarEncoding::Binary64 {
            return Err(
                "encodings must select binary64 for the first four wide-row scalars".into(),
            );
        }
        self.decode(
            "raw_values wide-row scalars must contain eight-byte pattern atoms",
            "values/raw_values: scalars must match raw_scalars",
        )
    }

    fn terminal(&self) -> Result<PatternValue<PatternTerminal, u64>, String> {
        self.decode(
            "raw_values wide-row terminal must contain exact one or a four-byte pattern atom",
            "encodings and values must match the exact raw_values terminal atom",
        )
    }
}

fn selectors_from_wire(
    values: Vec<u32>,
    raw: Vec<NativeBytes<Vec<u8>>>,
    offsets: Vec<u64>,
) -> Result<Vec<crate::om::compact::LocatedCompactIndex<u64>>, String> {
    values
        .into_iter()
        .zip(raw)
        .zip(offsets)
        .map(|((value, raw), offset)| {
            Ok(crate::om::compact::LocatedCompactIndex {
                atom: crate::om::compact::CompactIndexAtom::from_wire(value, &raw)
                    .map_err(|error| format!("selectors/raw_selectors: {error}"))?,
                offset,
            })
        })
        .collect()
}

impl TryFrom<FeaturePatternTransformLaneWire> for FeaturePatternTransformLane {
    type Error = String;

    fn try_from(wire: FeaturePatternTransformLaneWire) -> Result<Self, Self::Error> {
        let row_count = wire.keys.len();
        if row_count.checked_add(1) != Some(wire.declared_count) {
            return Err("declared_count must equal the row count plus one".into());
        }
        let width = match wire.layout {
            FeaturePatternTransformLayout::ScalarRows => 1,
            FeaturePatternTransformLayout::WideRows => 5,
        };
        let count = wire.values.len();
        if row_count.checked_mul(width) != Some(count)
            || wire.encodings.len() != count
            || wire.raw_values.len() != count
            || wire.value_source_offsets.len() != count
            || wire.places.len() != row_count
            || wire.raw_instances.len() != row_count
            || wire.instance_source_offsets.len() != row_count
        {
            return Err(
                "pattern transform columns must contain complete rows for the selected layout"
                    .into(),
            );
        }
        let values = wire
            .encodings
            .into_iter()
            .zip(wire.values)
            .zip(wire.raw_values)
            .zip(wire.value_source_offsets)
            .map(
                |(((encoding, value), raw), source_offset)| PatternScalarWire {
                    encoding,
                    value,
                    raw: raw.into_inner(),
                    source_offset,
                },
            )
            .collect::<Vec<_>>();
        if wire.keys.iter().collect::<BTreeSet<_>>().len() != row_count {
            return Err("keys must be distinct".into());
        }
        let ends = wire
            .places
            .into_iter()
            .zip(wire.keys)
            .zip(wire.raw_instances)
            .zip(wire.instance_source_offsets)
            .map(|(((place, key), raw), offset)| {
                Ok(LocatedPatternInstance {
                    instance: PatternInstance::from_wire(place, key, &raw)
                        .map_err(|error| format!("places/keys/raw_instances: {error}"))?,
                    offset,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let rows = match wire.layout {
            FeaturePatternTransformLayout::ScalarRows => {
                let rows = values
                    .as_chunks::<1>()
                    .0
                    .iter()
                    .zip(ends)
                    .map(|([value], end)| {
                        Ok(PatternRow {
                            values: value.shifted()?,
                            end,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                PatternRows::Scalar(BranchItems::new(rows)?)
            }
            FeaturePatternTransformLayout::WideRows => {
                let rows = values
                    .as_chunks::<5>()
                    .0
                    .iter()
                    .zip(ends)
                    .map(|([a, b, c, d, terminal], end)| {
                        Ok(PatternRow {
                            values: PatternWideValues {
                                first: [a.binary64()?, b.binary64()?, c.binary64()?, d.binary64()?],
                                terminal: terminal.terminal()?,
                            },
                            end,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                PatternRows::Wide(BranchItems::new(rows)?)
            }
        };
        Ok(Self {
            id: wire.id,
            operation_label: wire.operation_label,
            row_schema_index: wire.row_schema_index,
            rows,
            source_offset: wire.source_offset,
        })
    }
}

/// Exact counted instance-output lane carried by a bounded operation payload.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "FeatureMultiInstanceOutputLaneWire")]
pub(in crate::native) struct FeatureMultiInstanceOutputLane {
    /// Globally unique output-lane identity.
    pub(in crate::native) id: String,
    /// Owning `Multi Instance Output` operation label.
    pub(in crate::native) operation_label: String,
    /// Complete selector groups and their trailing references.
    outputs: crate::om::instances::MultiInstanceOutputs<u64>,
    /// Absolute source offset of the opening `25 01, count` field.
    source_offset: u64,
}

#[derive(Serialize, Deserialize)]
struct FeatureMultiInstanceOutputLaneWire {
    /// Globally unique output-lane identity.
    id: String,
    /// Owning `Multi Instance Output` operation label.
    operation_label: String,
    /// Count equal to the explicit row count plus one.
    #[serde(deserialize_with = "deserialize_reference_lane_count")]
    declared_count: usize,
    /// Ordered non-null source-topology tags.
    selectors: Vec<u32>,
    /// Exact compact-index source-topology tag tokens in row order.
    raw_selectors: Vec<NativeBytes<Vec<u8>>>,
    /// Ordered serialized instance ordinals.
    ordinals: NativeBytes<Vec<u8>>,
    /// Ordered target-label indices in the tracking table.
    row_indices: Vec<usize>,
    /// Total instance count, one greater than the instance-map handle count.
    #[serde(deserialize_with = "deserialize_reference_lane_count")]
    instance_count: usize,
    /// Ordered non-null instance-map handles; no geometry target is assigned.
    trailing_object_indices: Vec<u32>,
    /// Exact instance-map handle tokens in map order.
    raw_trailing_object_indices: Vec<NativeBytes<Vec<u8>>>,
    /// Absolute source offset of the opening `25 01, count` field.
    source_offset: u64,
    /// Absolute source offsets of the selector tokens.
    selector_source_offsets: Vec<u64>,
    /// Absolute source offsets of the trailing object-index tokens.
    trailing_object_index_source_offsets: Vec<u64>,
}

#[cfg(test)]
impl From<FeatureMultiInstanceOutputLane> for FeatureMultiInstanceOutputLaneWire {
    fn from(lane: FeatureMultiInstanceOutputLane) -> Self {
        Self {
            id: lane.id,
            operation_label: lane.operation_label,
            declared_count: lane.outputs.selectors().len() + 1,
            instance_count: lane.outputs.references().len() + 1,
            source_offset: lane.source_offset,
            selectors: lane
                .outputs
                .selectors()
                .iter()
                .map(|token| token.atom.value())
                .collect(),
            raw_selectors: lane
                .outputs
                .selectors()
                .iter()
                .map(|token| token.atom.raw().to_vec())
                .map(Into::into)
                .collect(),
            ordinals: (lane.outputs.ordinals().collect::<Vec<_>>()).into(),
            row_indices: (2..lane.outputs.selectors().len() + 2).collect(),
            selector_source_offsets: lane
                .outputs
                .selectors()
                .iter()
                .map(|token| token.offset)
                .collect(),
            trailing_object_indices: lane
                .outputs
                .references()
                .iter()
                .map(|token| token.token.value())
                .collect(),
            raw_trailing_object_indices: lane
                .outputs
                .references()
                .iter()
                .map(|token| token.token.raw().to_vec())
                .map(Into::into)
                .collect(),
            trailing_object_index_source_offsets: lane
                .outputs
                .references()
                .iter()
                .map(|token| token.offset)
                .collect(),
        }
    }
}

impl TryFrom<FeatureMultiInstanceOutputLaneWire> for FeatureMultiInstanceOutputLane {
    type Error = String;
    fn try_from(wire: FeatureMultiInstanceOutputLaneWire) -> Result<Self, Self::Error> {
        if wire.selectors.len().checked_add(1) != Some(wire.declared_count) {
            return Err("declared_count must equal the row count plus one".into());
        }
        let row_indices_end = wire
            .selectors
            .len()
            .checked_add(2)
            .ok_or("selectors length overflows row_indices")?;
        if wire.row_indices.iter().copied().ne(2..row_indices_end) {
            return Err("row_indices must enumerate rows from two".into());
        }
        if wire.trailing_object_indices.len().checked_add(1) != Some(wire.instance_count) {
            return Err("instance_count must equal the trailing reference count plus one".into());
        }
        if wire.raw_selectors.len() != wire.selectors.len()
            || wire.ordinals.len() != wire.selectors.len()
            || wire.selector_source_offsets.len() != wire.selectors.len()
        {
            return Err(
                "FeatureMultiInstanceOutputLane rows columns must have equal lengths".into(),
            );
        }
        if wire.raw_trailing_object_indices.len() != wire.trailing_object_indices.len()
            || wire.trailing_object_index_source_offsets.len() != wire.trailing_object_indices.len()
        {
            return Err("FeatureMultiInstanceOutputLane trailing_references columns must have equal lengths".into());
        }
        let rows = wire
            .selectors
            .into_iter()
            .zip(wire.raw_selectors)
            .zip(wire.ordinals)
            .zip(wire.selector_source_offsets)
            .map(|(((value, raw), ordinal), offset)| {
                Ok((
                    crate::om::compact::LocatedCompactIndex {
                        atom: crate::om::compact::CompactIndexAtom::from_wire(value, &raw)
                            .map_err(|error| format!("selectors/raw_selectors: {error}"))?,
                        offset,
                    },
                    ordinal,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let references = wire
            .trailing_object_indices
            .into_iter()
            .zip(wire.raw_trailing_object_indices)
            .zip(wire.trailing_object_index_source_offsets)
            .map(|((value, raw), offset)| {
                Ok(crate::om::PayloadObjectReference {
                    token: crate::om::reference_index::FeatureReferenceToken::from_wire(
                        value, &raw,
                    )
                    .map_err(|error| format!("trailing_object_indices: {error}"))?,
                    offset,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Self {
            id: wire.id,
            operation_label: wire.operation_label,
            source_offset: wire.source_offset,
            outputs: crate::om::instances::MultiInstanceOutputs::new(rows, references)?,
        })
    }
}

/// Exact counted selector lane carried by an identical-instance output payload.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "FeatureIdenticalInstanceOutputLaneWire")]
pub(in crate::native) struct FeatureIdenticalInstanceOutputLane {
    /// Globally unique output-lane identity.
    pub(in crate::native) id: String,
    /// Owning `IDENTICAL INSTANCE OUTPUT` operation label.
    pub(in crate::native) operation_label: String,
    /// Schema index preceding the count field.
    leading_schema_index: u8,
    /// Schema index framing the serialized count.
    count_schema_index: crate::om::IdenticalInstanceSchemaIndex,
    /// Ordered complete source tokens.
    selectors:
        crate::om::compact::CountedIndexMembers<crate::om::compact::LocatedCompactIndex<u64>>,
    /// Absolute source offset of the leading schema index.
    source_offset: u64,
}

#[derive(Serialize, Deserialize)]
struct FeatureIdenticalInstanceOutputLaneWire {
    /// Globally unique output-lane identity.
    id: String,
    /// Owning `IDENTICAL INSTANCE OUTPUT` operation label.
    operation_label: String,
    /// Schema index preceding the count field.
    leading_schema_index: u8,
    /// Schema index framing the serialized count.
    count_schema_index: u8,
    /// Three consecutive schema indices framing every selector row.
    row_schema_indices: NativeBytes<[u8; 3]>,
    /// Count including the implicit owner row.
    #[serde(deserialize_with = "deserialize_reference_lane_count")]
    declared_count: usize,
    /// Ordered non-null compact selectors.
    selectors: Vec<u32>,
    /// Exact compact-index selector tokens in row order.
    raw_selectors: Vec<NativeBytes<Vec<u8>>>,
    /// Absolute source offset of the leading schema index.
    source_offset: u64,
    /// Absolute source offsets of the selector tokens.
    selector_source_offsets: Vec<u64>,
}

#[cfg(test)]
impl From<FeatureIdenticalInstanceOutputLane> for FeatureIdenticalInstanceOutputLaneWire {
    fn from(lane: FeatureIdenticalInstanceOutputLane) -> Self {
        Self {
            id: lane.id,
            operation_label: lane.operation_label,
            leading_schema_index: lane.leading_schema_index,
            count_schema_index: lane.count_schema_index.value(),
            row_schema_indices: (lane.count_schema_index.row_indices()).into(),
            declared_count: usize::from(lane.selectors.declared_count()) - 1,
            source_offset: lane.source_offset,
            selectors: lane
                .selectors
                .as_slice()
                .iter()
                .map(|token| token.atom.value())
                .collect(),
            raw_selectors: lane
                .selectors
                .as_slice()
                .iter()
                .map(|token| token.atom.raw().to_vec())
                .map(Into::into)
                .collect(),
            selector_source_offsets: lane
                .selectors
                .as_slice()
                .iter()
                .map(|token| token.offset)
                .collect(),
        }
    }
}

impl TryFrom<FeatureIdenticalInstanceOutputLaneWire> for FeatureIdenticalInstanceOutputLane {
    type Error = String;
    fn try_from(wire: FeatureIdenticalInstanceOutputLaneWire) -> Result<Self, Self::Error> {
        let count_schema_index =
            crate::om::IdenticalInstanceSchemaIndex::new(wire.count_schema_index)
                .ok_or("count_schema_index must leave room for three row schema indices")?;
        if wire.row_schema_indices != count_schema_index.row_indices() {
            return Err("row_schema_indices must follow count_schema_index consecutively".into());
        }
        if wire.selectors.len().checked_add(1) != Some(wire.declared_count) {
            return Err("declared_count must equal the row count plus one".into());
        }
        if wire.raw_selectors.len() != wire.selectors.len()
            || wire.selector_source_offsets.len() != wire.selectors.len()
        {
            return Err(
                "FeatureIdenticalInstanceOutputLane selectors columns must have equal lengths"
                    .into(),
            );
        }
        Ok(Self {
            id: wire.id,
            operation_label: wire.operation_label,
            leading_schema_index: wire.leading_schema_index,
            count_schema_index,
            source_offset: wire.source_offset,
            selectors: crate::om::compact::CountedIndexMembers::new(selectors_from_wire(
                wire.selectors,
                wire.raw_selectors,
                wire.selector_source_offsets,
            )?)
            .map_err(|error| format!("selectors: {error}"))?,
        })
    }
}

pub(in crate::native) fn feature_pattern_references(
    container: &Container,
) -> Result<Vec<FeaturePatternReference>, cadmpeg_core::CodecError> {
    let references = resolved_feature_payload_references(container, |record, base| {
        Ok(PatternReferences::read(record).and_then(|decoded| {
            let layout = decoded.layout();
            decoded
                .into_references()
                .into_iter()
                .map(|reference| {
                    let offset = cadmpeg_core::decode::u64_from_index(reference.offset);
                    Some(((reference.token, layout), base.checked_add(offset)?))
                })
                .collect()
        }))
    })?;
    references
        .into_iter()
        .map(|reference| {
            let (token, layout) = reference.token;
            let ordinal = u32::try_from(reference.ordinal).map_err(|_| {
                cadmpeg_core::CodecError::malformed("NX pattern reference ordinal exceeds u32")
            })?;
            Ok(FeaturePatternReference {
                id: format_feature_history_id(
                    "pattern-reference",
                    &reference.section_key,
                    reference.operation_ordinal,
                    Some(reference.ordinal),
                ),
                operation_label: format_feature_history_id(
                    "operation-label",
                    &reference.section_key,
                    reference.operation_ordinal,
                    None,
                ),
                layout,
                ordinal,
                token,
                data_block: reference.data_block,
                source_offset: reference.source_offset,
            })
        })
        .collect()
}

pub(in crate::native) fn feature_pattern_counted_reference_lanes(
    container: &Container,
) -> Result<Vec<FeaturePatternCountedReferenceLane>, cadmpeg_core::CodecError> {
    let indexed = container.indexed_om_sections();
    collect_operation_lanes(
        container,
        "pattern-counted-reference-lane",
        |payload, entry_offset| {
            CountedPatternReferences::read(payload).and_then(|lane| {
                lane.resolve(entry_offset, |token| {
                    unique_offset_data_block_id(&indexed, token.value())
                })
            })
        },
        |id, operation_label, _, references| FeaturePatternCountedReferenceLane {
            id,
            operation_label,
            references,
        },
    )
}

pub(in crate::native) fn feature_pattern_construction_payloads(
    container: &Container,
    labels: &[FeatureOperationLabel],
    references: &[FeaturePatternReference],
) -> Result<Vec<FeatureConstructionPayload>, cadmpeg_core::CodecError> {
    let blocks = offset_data_block_bytes(container)?;
    let kinds = labels
        .iter()
        .map(|label| (label.id.as_str(), label.value.as_str()))
        .collect::<BTreeMap<_, _>>();
    let operations = references
        .iter()
        .map(|reference| reference.operation_label.as_str())
        .collect::<BTreeSet<_>>();
    let mut output = Vec::new();
    for operation_label in operations {
        let Some(kind) = kinds.get(operation_label) else {
            continue;
        };
        let operation_kind = match *kind {
            "Pattern Feature" => FeaturePatternKind::Feature,
            "Pattern Geometry" => FeaturePatternKind::Geometry,
            _ => continue,
        };
        let Some(graph) = super::ordered_by_ordinal(
            references,
            operation_label,
            |reference| &reference.operation_label,
            |reference| reference.ordinal,
        ) else {
            continue;
        };
        if !matches!(graph.len(), 9 | 10)
            || graph
                .iter()
                .any(|reference| reference.layout != graph[0].layout)
        {
            continue;
        }
        let Some(data_blocks) = graph
            .iter()
            .map(|reference| reference.data_block.clone())
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        if !blocks_share_one_store(&data_blocks) {
            continue;
        }
        let Some(content) = FeaturePayloadContent::from_source(data_blocks, &blocks)? else {
            continue;
        };
        let Some((_, operation_key)) = operation_label.rsplit_once('#') else {
            continue;
        };
        let id = format!("nx:feature-history:pattern-construction-payload#{operation_key}");
        let construction_references = graph.iter().map(|reference| reference.id.clone()).collect();
        let record = FeatureConstructionPayload {
            id,
            operation_label: operation_label.to_owned(),
            owner: FeatureConstructionOwner::Pattern {
                operation_kind,
                reference_layout: graph[0].layout,
                construction_references,
            },
            content,
        };

        output.push(record);
    }
    Ok(output)
}

pub(in crate::native) fn feature_pattern_construction_strings(
    container: &Container,
    payloads: &[FeatureConstructionPayload],
) -> Result<Vec<FeaturePatternConstructionString>, CodecError> {
    construction_printable_strings(container, payloads, |payload, string, value| {
        FeaturePatternConstructionString {
            id: string.id,
            operation_label: payload.operation_label.clone(),
            construction_payload: payload.id.clone(),
            ordinal: string.ordinal,
            value,
            payload_offset: string.payload_offset,
            source_offset: string.source_offset,
        }
    })
}

pub(in crate::native) fn feature_pattern_construction_binary64_lanes(
    container: &Container,
    payloads: &[FeatureConstructionPayload],
) -> Result<Vec<FeaturePatternConstructionBinary64Lane>, CodecError> {
    construction_payload_scalar_lanes(
        container,
        payloads,
        "-binary64-lane-",
        "NX pattern binary64 lane ordinal exceeds its local bound",
        crate::om::construction_binary64_lanes,
        |payload, id, ordinal, lane, joined| {
            let source_offset = joined.source_offset(lane.offset())?;
            let lane = lane.map_locations(|offset, ()| joined.source_offset(offset))?;
            Some(FeaturePatternConstructionBinary64Lane {
                id,
                operation_label: payload.operation_label.clone(),
                construction_payload: payload.id.clone(),
                ordinal,
                lane,
                source_offset,
            })
        },
    )
}

fn relocate_offset(entry_offset: u64, offset: usize, err: &'static str) -> Result<u64, CodecError> {
    entry_offset
        .checked_add(cadmpeg_core::decode::u64_from_index(offset))
        .ok_or_else(|| CodecError::malformed(err))
}

fn relocate_compact_index(
    entry_offset: u64,
    token: crate::om::compact::LocatedCompactIndex<usize>,
    err: &'static str,
) -> Result<crate::om::compact::LocatedCompactIndex<u64>, CodecError> {
    Ok(crate::om::compact::LocatedCompactIndex {
        atom: token.atom,
        offset: relocate_offset(entry_offset, token.offset, err)?,
    })
}

fn relocate_pattern_value<A>(
    entry_offset: u64,
    value: PatternValue<A, usize>,
    err: &'static str,
) -> Result<PatternValue<A, u64>, CodecError> {
    Ok(PatternValue {
        scalar: value.scalar,
        offset: relocate_offset(entry_offset, value.offset, err)?,
    })
}

fn relocate_pattern_instance(
    entry_offset: u64,
    end: LocatedPatternInstance<usize>,
    err: &'static str,
) -> Result<LocatedPatternInstance<u64>, CodecError> {
    Ok(LocatedPatternInstance {
        instance: end.instance,
        offset: relocate_offset(entry_offset, end.offset, err)?,
    })
}

fn relocate_pattern_rows(
    entry_offset: u64,
    rows: PatternRows<usize>,
) -> Result<PatternRows<u64>, CodecError> {
    const ERR: &str = "NX pattern transform lane source offset overflows";
    match rows {
        PatternRows::Scalar(rows) => {
            let relocated = rows
                .into_vec()
                .into_iter()
                .map(|row| {
                    Ok(PatternRow {
                        values: relocate_pattern_value(entry_offset, row.values, ERR)?,
                        end: relocate_pattern_instance(entry_offset, row.end, ERR)?,
                    })
                })
                .collect::<Result<Vec<_>, CodecError>>()?;
            BranchItems::new(relocated)
                .map(PatternRows::Scalar)
                .map_err(CodecError::malformed)
        }
        PatternRows::Wide(rows) => {
            let relocated = rows
                .into_vec()
                .into_iter()
                .map(|row| {
                    let [a, b, c, d] = row.values.first;
                    Ok(PatternRow {
                        values: PatternWideValues {
                            first: [
                                relocate_pattern_value(entry_offset, a, ERR)?,
                                relocate_pattern_value(entry_offset, b, ERR)?,
                                relocate_pattern_value(entry_offset, c, ERR)?,
                                relocate_pattern_value(entry_offset, d, ERR)?,
                            ],
                            terminal: relocate_pattern_value(
                                entry_offset,
                                row.values.terminal,
                                ERR,
                            )?,
                        },
                        end: relocate_pattern_instance(entry_offset, row.end, ERR)?,
                    })
                })
                .collect::<Result<Vec<_>, CodecError>>()?;
            BranchItems::new(relocated)
                .map(PatternRows::Wide)
                .map_err(CodecError::malformed)
        }
    }
}

pub(in crate::native) fn feature_pattern_transform_lanes(
    container: &Container,
) -> Result<Vec<FeaturePatternTransformLane>, cadmpeg_core::CodecError> {
    super::collect_operation_records(
        container,
        "pattern-transform-lane",
        |_section, record, entry_offset, id, operation_label| {
            let Some(lane) = crate::om::pattern_payload_transform_lane(record.payload_view())
            else {
                return Ok(None);
            };
            let source_offset = relocate_offset(
                entry_offset,
                lane.offset,
                "NX pattern transform lane source offset overflows",
            )?;
            let rows = relocate_pattern_rows(entry_offset, lane.rows)?;
            Ok(Some(FeaturePatternTransformLane {
                id,
                operation_label,
                row_schema_index: lane.row_schema_index,
                rows,
                source_offset,
            }))
        },
    )
}

pub(in crate::native) fn feature_multi_instance_output_lanes(
    container: &Container,
) -> Result<Vec<FeatureMultiInstanceOutputLane>, cadmpeg_core::CodecError> {
    const ERR: &str = "NX multi-instance output lane source offset overflows";
    super::collect_operation_records(
        container,
        "multi-instance-output-lane",
        |_section, record, entry_offset, id, operation_label| {
            let Some(lane) = crate::om::multi_instance_output_payload_lane(record.payload_view())
            else {
                return Ok(None);
            };
            let source_offset = relocate_offset(entry_offset, lane.offset, ERR)?;
            let selectors = lane.outputs.selectors();
            let mut rows = Vec::new();
            rows.try_reserve_exact(selectors.len())
                .map_err(|_| CodecError::malformed("NX multi-instance row allocation failed"))?;
            for (index, selector) in selectors.iter().enumerate() {
                let value = selector.atom.value();
                let ordinal = selectors[..index]
                    .iter()
                    .filter(|prior| prior.atom.value() == value)
                    .try_fold(2_u8, |ordinal, _| ordinal.checked_add(1))
                    .ok_or_else(|| {
                        CodecError::malformed("NX multi-instance output ordinal overflows u8")
                    })?;
                rows.push((
                    relocate_compact_index(entry_offset, *selector, ERR)?,
                    ordinal,
                ));
            }
            let references = lane
                .outputs
                .references()
                .iter()
                .map(|reference| {
                    Ok(crate::om::PayloadObjectReference {
                        token: reference.token,
                        offset: relocate_offset(entry_offset, reference.offset, ERR)?,
                    })
                })
                .collect::<Result<Vec<_>, CodecError>>()?;
            let outputs = crate::om::instances::MultiInstanceOutputs::new(rows, references)
                .map_err(CodecError::malformed)?;
            Ok(Some(FeatureMultiInstanceOutputLane {
                id,
                operation_label,
                outputs,
                source_offset,
            }))
        },
    )
}

pub(in crate::native) fn feature_identical_instance_output_lanes(
    container: &Container,
) -> Result<Vec<FeatureIdenticalInstanceOutputLane>, cadmpeg_core::CodecError> {
    const ERR: &str = "NX identical-instance output lane source offset overflows";
    super::collect_operation_records(
        container,
        "identical-instance-output-lane",
        |_section, record, entry_offset, id, operation_label| {
            let Some(lane) =
                crate::om::identical_instance_output_payload_lane(record.payload_view())
            else {
                return Ok(None);
            };
            let source_offset = relocate_offset(entry_offset, lane.offset, ERR)?;
            let selectors = lane
                .selectors
                .into_iter()
                .map(|token| relocate_compact_index(entry_offset, token, ERR))
                .collect::<Result<Vec<_>, CodecError>>()?;
            let selectors = crate::om::compact::CountedIndexMembers::new(selectors)
                .map_err(CodecError::malformed)?;
            Ok(Some(FeatureIdenticalInstanceOutputLane {
                id,
                operation_label,
                leading_schema_index: lane.leading_schema_index,
                count_schema_index: lane.count_schema_index,
                selectors,
                source_offset,
            }))
        },
    )
}

use super::deserialize_reference_lane_count;

#[cfg(test)]
mod tests;

cadmpeg_core::named_optional_field!(deserialize_data_block, String, "data_block");
