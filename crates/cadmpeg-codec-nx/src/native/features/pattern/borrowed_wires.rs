// SPDX-License-Identifier: Apache-2.0
//! Borrowed pattern lane columns retain the existing flat JSON shape.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::native::bytes::NativeBytes;

use super::super::borrowed_wires::{
    serialize_feature_header, serialize_located_tokens, serialize_payload_scalar_lane,
};
use super::{
    FeatureIdenticalInstanceOutputLane, FeaturePatternConstructionBinary64Lane,
    FeaturePatternCountedReferenceLane,
};
use cadmpeg_core::iter_wire::IterWire;
use serde::ser::SerializeMap;
use serde::Serialize;

struct RawToken(crate::om::reference_index::PayloadIndexToken);

impl Serialize for RawToken {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        NativeBytes::from(self.0.raw()).serialize(serializer)
    }
}

impl Serialize for FeaturePatternCountedReferenceLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry(
            "declared_count",
            &usize::from(self.references.declared_count()),
        )?;
        wire.serialize_entry(
            "object_indices",
            &IterWire(self.references.iter().map(|(_, token, _)| token.value())),
        )?;
        wire.serialize_entry(
            "raw_object_indices",
            &IterWire(self.references.iter().map(|(_, token, _)| RawToken(token))),
        )?;
        wire.serialize_entry(
            "data_blocks",
            &IterWire(
                self.references
                    .iter()
                    .map(|(_, _, target)| target.as_deref()),
            ),
        )?;
        wire.serialize_entry("source_offset", &self.references.offset())?;
        wire.serialize_entry(
            "object_index_source_offsets",
            &IterWire(self.references.iter().map(|(offset, _, _)| offset)),
        )?;
        wire.end()
    }
}

impl Serialize for FeaturePatternConstructionBinary64Lane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_payload_scalar_lane(
            &mut wire,
            (
                &self.id,
                &self.operation_label,
                "construction_payload",
                &self.construction_payload,
                self.ordinal,
            ),
            |_| Ok(()),
            (&self.lane, self.source_offset),
            |atom| atom.value().get(),
            |atom| NativeBytes::from(atom.raw()),
        )?;
        wire.end()
    }
}

impl Serialize for FeatureIdenticalInstanceOutputLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("leading_schema_index", &self.leading_schema_index)?;
        wire.serialize_entry("count_schema_index", &self.count_schema_index.value())?;
        wire.serialize_entry(
            "row_schema_indices",
            &NativeBytes::from(self.count_schema_index.row_indices()),
        )?;
        let declared_count = self
            .selectors
            .declared_count()
            .checked_sub(1)
            .ok_or_else(|| {
                serde::ser::Error::custom("identical instance declared_count underflow")
            })?;
        wire.serialize_entry("declared_count", &usize::from(declared_count))?;
        serialize_located_tokens(
            &mut wire,
            ("selectors", "raw_selectors", None, None),
            self.selectors
                .as_slice()
                .iter()
                .map(|token| (token.atom.value(), token.atom.raw(), None, token.offset)),
        )?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.serialize_entry(
            "selector_source_offsets",
            &IterWire(self.selectors.as_slice().iter().map(|token| token.offset)),
        )?;
        wire.end()
    }
}

#[derive(Clone)]
struct PatternScalars<'a> {
    rows: &'a super::PatternRows<u64>,
    at: usize,
}

struct RawPatternScalar<'a>(PatternScalarRef<'a>);

impl Serialize for RawPatternScalar<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        NativeBytes::from(self.0.raw).serialize(serializer)
    }
}

#[derive(Clone, Copy)]
struct PatternScalarRef<'a> {
    encoding: super::PatternScalarEncoding,
    value: f64,
    raw: &'a [u8],
    offset: u64,
}

impl<'a> PatternScalarRef<'a> {
    fn from_value<A: super::PatternScalarAtom>(value: &'a super::PatternValue<A, u64>) -> Self {
        Self {
            encoding: value.scalar.encoding(),
            value: value.scalar.value(),
            raw: value.scalar.raw(),
            offset: value.offset,
        }
    }
}

impl<'a> Iterator for PatternScalars<'a> {
    type Item = PatternScalarRef<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        let next_at = self.at.checked_add(1)?;
        let value = match self.rows {
            super::PatternRows::Scalar(rows) => {
                PatternScalarRef::from_value(&rows.as_slice().get(self.at)?.values)
            }
            super::PatternRows::Wide(rows) => {
                let row_index = self.at.checked_div(5)?;
                let field_index = self.at.checked_rem(5)?;
                let row = rows.as_slice().get(row_index)?;
                match field_index {
                    0..=3 => PatternScalarRef::from_value(&row.values.first[field_index]),
                    _ => PatternScalarRef::from_value(&row.values.terminal),
                }
            }
        };
        self.at = next_at;
        Some(value)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let total = match self.rows {
            super::PatternRows::Scalar(rows) => Some(rows.len()),
            super::PatternRows::Wide(rows) => rows.len().checked_mul(5),
        };
        let Some(len) = total.and_then(|total| total.checked_sub(self.at)) else {
            return (0, None);
        };
        (len, Some(len))
    }
}

impl Serialize for super::FeaturePatternTransformLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("row_schema_index", &self.row_schema_index)?;
        let layout = match self.rows {
            super::PatternRows::Scalar(_) => super::FeaturePatternTransformLayout::ScalarRows,
            super::PatternRows::Wide(_) => super::FeaturePatternTransformLayout::WideRows,
        };
        wire.serialize_entry("layout", &layout)?;
        wire.serialize_entry("declared_count", &usize::from(self.rows.declared_count()))?;
        let scalars = PatternScalars {
            rows: &self.rows,
            at: 0,
        };
        wire.serialize_entry(
            "encodings",
            &IterWire(scalars.clone().map(|value| value.encoding)),
        )?;
        wire.serialize_entry(
            "values",
            &IterWire(scalars.clone().map(|value| value.value)),
        )?;
        wire.serialize_entry(
            "raw_values",
            &IterWire(scalars.clone().map(RawPatternScalar)),
        )?;
        let ends = self.rows.instances();
        wire.serialize_entry(
            "places",
            &IterWire(ends.iter().map(|end| end.instance.place())),
        )?;
        wire.serialize_entry("keys", &IterWire(ends.iter().map(|end| end.instance.key())))?;
        wire.serialize_entry(
            "raw_instances",
            &IterWire(
                ends.iter()
                    .map(|end| cadmpeg_ir::native::bytes::NativeBytes::from(end.instance.raw())),
            ),
        )?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.serialize_entry(
            "value_source_offsets",
            &IterWire(scalars.map(|value| value.offset)),
        )?;
        wire.serialize_entry(
            "instance_source_offsets",
            &IterWire(ends.iter().map(|end| end.offset)),
        )?;
        wire.end()
    }
}

impl Serialize for super::FeatureMultiInstanceOutputLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        let selectors = self.outputs.selectors();
        let references = self.outputs.references();
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        let declared_count = selectors
            .len()
            .checked_add(1)
            .ok_or_else(|| serde::ser::Error::custom("multi-instance declared_count overflow"))?;
        wire.serialize_entry("declared_count", &declared_count)?;
        wire.serialize_entry(
            "selectors",
            &IterWire(selectors.iter().map(|token| token.atom.value())),
        )?;
        wire.serialize_entry(
            "raw_selectors",
            &IterWire(
                selectors
                    .iter()
                    .map(|token| cadmpeg_ir::native::bytes::NativeBytes::from(token.atom.raw())),
            ),
        )?;
        let mut ordinals = Vec::new();
        ordinals
            .try_reserve_exact(selectors.len())
            .map_err(serde::ser::Error::custom)?;
        for (index, selector) in selectors.iter().enumerate() {
            let value = selector.atom.value();
            let ordinal = selectors[..index]
                .iter()
                .filter(|token| token.atom.value() == value)
                .try_fold(2_u8, |ordinal, _| ordinal.checked_add(1))
                .ok_or_else(|| serde::ser::Error::custom("multi-instance ordinal overflow"))?;
            ordinals.push(ordinal);
        }
        wire.serialize_entry("ordinals", &NativeBytes::from(ordinals.as_slice()))?;
        let row_indices_end = selectors
            .len()
            .checked_add(2)
            .ok_or_else(|| serde::ser::Error::custom("multi-instance row_indices overflow"))?;
        wire.serialize_entry("row_indices", &IterWire(2..row_indices_end))?;
        let instance_count = references
            .len()
            .checked_add(1)
            .ok_or_else(|| serde::ser::Error::custom("multi-instance instance_count overflow"))?;
        wire.serialize_entry("instance_count", &instance_count)?;
        wire.serialize_entry(
            "trailing_object_indices",
            &IterWire(references.iter().map(|token| token.token.value())),
        )?;
        wire.serialize_entry(
            "raw_trailing_object_indices",
            &IterWire(
                references
                    .iter()
                    .map(|token| cadmpeg_ir::native::bytes::NativeBytes::from(token.token.raw())),
            ),
        )?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.serialize_entry(
            "selector_source_offsets",
            &IterWire(selectors.iter().map(|token| token.offset)),
        )?;
        wire.serialize_entry(
            "trailing_object_index_source_offsets",
            &IterWire(references.iter().map(|token| token.offset)),
        )?;
        wire.end()
    }
}
