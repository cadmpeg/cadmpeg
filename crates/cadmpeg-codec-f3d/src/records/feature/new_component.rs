// SPDX-License-Identifier: Apache-2.0
//! A new-component group and its linked occurrence step.

use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

use crate::records::identity::NativeRecordId;

cadmpeg_core::named_optional_field!(deserialize_row_matrix, [FiniteReal; 16], "matrix");

/// One row of a new-component group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignNewComponentRow {
    /// The operand-path locator that the row names.
    pub(crate) locator_record_index: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_row_matrix"
    )]
    pub(crate) matrix: Option<[FiniteReal; 16]>,
}

/// The rows of one group and its links to the step and the carrier, read from
/// one Design stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Wire")]
pub(crate) struct DesignNewComponent {
    pub(crate) id: String,
    pub(crate) byte_offset: u64,
    pub(crate) record_index: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) rows: Vec<DesignNewComponentRow>,
    pub(crate) step_record_index: u32,
    pub(crate) step_byte_offset: u64,
    pub(crate) occurrence_record_index: u32,
    /// The no-result flag of the step.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) no_result: bool,
    /// The rolled-back flag of the step.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) rolled_back: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    id: String,
    byte_offset: u64,
    record_index: u32,
    #[serde(default)]
    rows: Vec<DesignNewComponentRow>,
    step_record_index: u32,
    step_byte_offset: u64,
    occurrence_record_index: u32,
    #[serde(default)]
    no_result: bool,
    #[serde(default)]
    rolled_back: bool,
}

impl DesignNewComponent {
    /// This group, when its identity and its links are valid.
    pub(crate) fn admit(self) -> Result<Self, String> {
        NativeRecordId::try_f3d_new(self.id.clone(), "design-new-component", self.byte_offset)?;
        let links = [
            self.record_index,
            self.step_record_index,
            self.occurrence_record_index,
        ];
        let [group, step, occurrence] = links;
        if links.contains(&0) || group == step || group == occurrence || step == occurrence {
            return Err("new-component group has invalid links or offsets".into());
        }
        if self
            .rows
            .iter()
            .any(|row| row.locator_record_index == 0 || links.contains(&row.locator_record_index))
        {
            return Err("new-component group has a row without its own locator".into());
        }
        Ok(self)
    }
}

impl TryFrom<Wire> for DesignNewComponent {
    type Error = String;

    fn try_from(wire: Wire) -> Result<Self, Self::Error> {
        Self {
            id: wire.id,
            byte_offset: wire.byte_offset,
            record_index: wire.record_index,
            rows: wire.rows,
            step_record_index: wire.step_record_index,
            step_byte_offset: wire.step_byte_offset,
            occurrence_record_index: wire.occurrence_record_index,
            no_result: wire.no_result,
            rolled_back: wire.rolled_back,
        }
        .admit()
    }
}

#[cfg(test)]
mod tests {
    use super::DesignNewComponent;
    use cadmpeg_core::serde_erase::json;

    fn wire() -> serde_json::Value {
        cadmpeg_core::json!({
            "id": "f3d:Design/BulkStream.dat:design-new-component#100",
            "byte_offset": 100,
            "record_index": 10,
            "step_record_index": 11,
            "step_byte_offset": 200,
            "occurrence_record_index": 12
        })
    }

    #[test]
    fn rows_and_flags_round_trip_and_default_to_none() {
        let plain: DesignNewComponent = json::from_value(wire()).unwrap();
        assert!(plain.rows.is_empty() && !plain.no_result && !plain.rolled_back);
        assert_eq!(json::to_value(&plain).unwrap(), wire());
        let mut full = wire();
        full["rows"] = cadmpeg_core::json!([
            {"locator_record_index": 20},
            {"locator_record_index": 21, "matrix": [
                1.0, 0.0, 0.0, 2.5, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0
            ]}
        ]);
        full["no_result"] = cadmpeg_core::json!(true);
        full["rolled_back"] = cadmpeg_core::json!(true);
        let read: DesignNewComponent = json::from_value(full.clone()).unwrap();
        assert_eq!(read.rows.len(), 2);
        assert_eq!(json::to_value(&read).unwrap(), full);
        for locator in [0, 10, 11, 12] {
            let mut refused = full.clone();
            refused["rows"][0]["locator_record_index"] = cadmpeg_core::json!(locator);
            assert!(json::from_value::<DesignNewComponent>(refused).is_err());
        }
        let mut null = full;
        null["rows"][1]["matrix"] = serde_json::Value::Null;
        assert!(json::from_value::<DesignNewComponent>(null).is_err());
    }
}
