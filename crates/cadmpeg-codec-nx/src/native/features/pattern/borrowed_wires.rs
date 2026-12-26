// SPDX-License-Identifier: Apache-2.0
//! Borrowed pattern lane columns retain the existing flat JSON shape.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::super::borrowed_wires::serialize_scalar_lane;
use super::{
    FeatureIdenticalInstanceOutputLane, FeaturePatternConstructionBinary64Lane,
    FeaturePatternCountedReferenceLane,
};
use cadmpeg_core::iter_wire::IterWire;
use serde::ser::SerializeMap;
use serde::Serialize;

struct RawPatternIndex(crate::om::reference_index::PayloadIndexToken);

impl Serialize for RawPatternIndex {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        NativeBytes::from(self.0.raw()).serialize(serializer)
    }
}

impl Serialize for FeaturePatternCountedReferenceLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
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
            &IterWire(
                self.references
                    .iter()
                    .map(|(_, token, _)| RawPatternIndex(token)),
            ),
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
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("construction_payload", &self.construction_payload)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        serialize_scalar_lane(
            &mut wire,
            &self.lane,
            self.source_offset,
            |atom| atom.value().get(),
            |atom| NativeBytes::from(atom.raw()),
        )?;
        wire.end()
    }
}

impl Serialize for FeatureIdenticalInstanceOutputLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("leading_schema_index", &self.leading_schema_index)?;
        wire.serialize_entry("count_schema_index", &self.count_schema_index.value())?;
        wire.serialize_entry(
            "row_schema_indices",
            &NativeBytes::from(self.count_schema_index.row_indices()),
        )?;
        wire.serialize_entry(
            "declared_count",
            &(usize::from(self.selectors.declared_count()) - 1),
        )?;
        wire.serialize_entry(
            "selectors",
            &IterWire(
                self.selectors
                    .as_slice()
                    .iter()
                    .map(|token| token.atom.value()),
            ),
        )?;
        wire.serialize_entry(
            "raw_selectors",
            &IterWire(
                self.selectors
                    .as_slice()
                    .iter()
                    .map(|token| cadmpeg_ir::native::bytes::NativeBytes::from(token.atom.raw())),
            ),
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
    rows: &'a super::PatternRows<crate::om::compact::LocatedCompactIndex<u64>, u64>,
    at: usize,
}

struct RawPatternScalar<'a>(PatternScalarRef<'a>);

impl Serialize for RawPatternScalar<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        NativeBytes::from(self.0.raw()).serialize(serializer)
    }
}

enum PatternScalarRef<'a> {
    Shifted(&'a super::PatternValue<super::PatternAtom, u64>),
    Binary64(&'a super::PatternValue<super::PatternWide, u64>),
    Terminal(&'a super::PatternValue<super::PatternTerminal, u64>),
}

impl PatternScalarRef<'_> {
    fn encoding(&self) -> super::PatternScalarEncoding {
        match self {
            Self::Shifted(value) => value.scalar.encoding(),
            Self::Binary64(_) => super::PatternScalarEncoding::Binary64,
            Self::Terminal(value) => value.scalar.encoding(),
        }
    }
    fn value(&self) -> f64 {
        match self {
            Self::Shifted(value) => value.scalar.value().get(),
            Self::Binary64(value) => value.scalar.value().get(),
            Self::Terminal(value) => value.scalar.value().get(),
        }
    }
    fn raw(&self) -> &[u8] {
        match self {
            Self::Shifted(value) => value.scalar.raw(),
            Self::Binary64(value) => value.scalar.as_bytes(),
            Self::Terminal(value) => value.scalar.raw(),
        }
    }
    fn offset(&self) -> u64 {
        match self {
            Self::Shifted(value) => value.offset,
            Self::Binary64(value) => value.offset,
            Self::Terminal(value) => value.offset,
        }
    }
}

impl<'a> Iterator for PatternScalars<'a> {
    type Item = PatternScalarRef<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        let value = match self.rows {
            super::PatternRows::Scalar(rows) => {
                Self::Item::Shifted(&rows.as_slice().get(self.at)?.values)
            }
            super::PatternRows::Wide(rows) => {
                let row = rows.as_slice().get(self.at / 5)?;
                match self.at % 5 {
                    0..=3 => Self::Item::Binary64(&row.values.first[self.at % 5]),
                    _ => Self::Item::Terminal(&row.values.terminal),
                }
            }
        };
        self.at += 1;
        Some(value)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = match self.rows {
            super::PatternRows::Scalar(rows) => rows.len(),
            super::PatternRows::Wide(rows) => rows.len() * 5,
        } - self.at;
        (len, Some(len))
    }
}

impl Serialize for super::FeaturePatternTransformLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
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
            &IterWire(scalars.clone().map(|value| value.encoding())),
        )?;
        wire.serialize_entry(
            "values",
            &IterWire(scalars.clone().map(|value| value.value())),
        )?;
        wire.serialize_entry(
            "raw_values",
            &IterWire(scalars.clone().map(RawPatternScalar)),
        )?;
        match &self.rows {
            super::PatternRows::Scalar(rows) => {
                wire.serialize_entry(
                    "selectors",
                    &IterWire(rows.as_slice().iter().map(|row| row.selector.atom.value())),
                )?;
                wire.serialize_entry(
                    "raw_selectors",
                    &IterWire(rows.as_slice().iter().map(|row| {
                        cadmpeg_ir::native::bytes::NativeBytes::from(row.selector.atom.raw())
                    })),
                )?;
            }
            super::PatternRows::Wide(rows) => {
                wire.serialize_entry(
                    "selectors",
                    &IterWire(rows.as_slice().iter().map(|row| row.selector.atom.value())),
                )?;
                wire.serialize_entry(
                    "raw_selectors",
                    &IterWire(rows.as_slice().iter().map(|row| {
                        cadmpeg_ir::native::bytes::NativeBytes::from(row.selector.atom.raw())
                    })),
                )?;
            }
        }
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.serialize_entry(
            "value_source_offsets",
            &IterWire(scalars.map(|value| value.offset())),
        )?;
        match &self.rows {
            super::PatternRows::Scalar(rows) => wire.serialize_entry(
                "selector_source_offsets",
                &IterWire(rows.as_slice().iter().map(|row| row.selector.offset)),
            )?,
            super::PatternRows::Wide(rows) => wire.serialize_entry(
                "selector_source_offsets",
                &IterWire(rows.as_slice().iter().map(|row| row.selector.offset)),
            )?,
        }
        wire.end()
    }
}

impl Serialize for super::FeatureMultiInstanceOutputLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        let selectors = self.outputs.selectors();
        let references = self.outputs.references();
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("declared_count", &(selectors.len() + 1))?;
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
        wire.serialize_entry(
            "ordinals",
            &NativeBytes::iter_wire((0..selectors.len()).map(|index| {
                let value = selectors[index].atom.value();
                selectors[..index]
                    .iter()
                    .filter(|token| token.atom.value() == value)
                    .fold(2_u8, |ordinal, _| ordinal + 1)
            })),
        )?;
        wire.serialize_entry("row_indices", &IterWire(2..selectors.len() + 2))?;
        wire.serialize_entry("instance_count", &(references.len() + 1))?;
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
