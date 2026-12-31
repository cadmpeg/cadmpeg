// SPDX-License-Identifier: Apache-2.0
//! One checked attribute-field position and the legacy derived wire fields.

use serde::{Deserialize, Serialize};

use cadmpeg_parasolid::xt::attribute::AttributeField;
use cadmpeg_parasolid::xt::attribute::FieldPosition;

use super::{ParasolidAttributeFieldUse, ParasolidAttributeFieldValueKind};

#[derive(Serialize, Deserialize)]
pub(super) struct FieldUseWire<S = String> {
    /// Globally unique relation identity.
    id: S,
    /// Zero-based inflated Parasolid stream ordinal.
    stream_ordinal: u32,
    /// Resolved class relation for the attribute instance.
    attribute_class_use: S,
    /// Type-81 attribute-instance record.
    entity_51_record: S,
    /// Uniquely matched attribute definition.
    attribute_definition: S,
    /// Zero-based position in the type-80 field declaration.
    field_ordinal: u32,
    /// Declared type-80 field code.
    field_code: AttributeField,
    /// Zero-based position in the complete type-81 reference lane.
    reference_ordinal: u32,
    /// Resolved value-record family.
    value_kind: ParasolidAttributeFieldValueKind,
    /// Type-81-to-value relation carrying this field.
    value_use: S,
    /// Uniquely resolved value record.
    value_record: S,
    /// Offset of the owning type-81 record in the inflated stream.
    inflated_offset: u64,
}

impl Serialize for ParasolidAttributeFieldUse {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        FieldUseWire {
            id: &self.id,
            stream_ordinal: self.stream_ordinal,
            attribute_class_use: &self.attribute_class_use,
            entity_51_record: &self.entity_51_record,
            attribute_definition: &self.attribute_definition,
            field_ordinal: self.position.field_ordinal(),
            field_code: self.value_kind.field_code(),
            reference_ordinal: self.position.reference_ordinal(),
            value_kind: self.value_kind,
            value_use: &self.value_use,
            value_record: &self.value_record,
            inflated_offset: self.inflated_offset,
        }
        .serialize(serializer)
    }
}

impl TryFrom<FieldUseWire> for ParasolidAttributeFieldUse {
    type Error = &'static str;

    fn try_from(wire: FieldUseWire) -> Result<Self, Self::Error> {
        let position = FieldPosition::try_from(wire.reference_ordinal)?;
        if position.field_ordinal() != wire.field_ordinal {
            return Err("field_ordinal disagrees with reference_ordinal");
        }
        if wire.field_code != wire.value_kind.field_code() {
            return Err("field_code disagrees with value_kind");
        }
        Ok(Self {
            position,
            id: wire.id,
            stream_ordinal: wire.stream_ordinal,
            attribute_class_use: wire.attribute_class_use,
            entity_51_record: wire.entity_51_record,
            attribute_definition: wire.attribute_definition,
            value_kind: wire.value_kind,
            value_use: wire.value_use,
            value_record: wire.value_record,
            inflated_offset: wire.inflated_offset,
        })
    }
}
