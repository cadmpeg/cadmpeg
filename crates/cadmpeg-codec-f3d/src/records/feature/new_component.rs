// SPDX-License-Identifier: Apache-2.0
//! A new-component group and its linked occurrence step.

use serde::{Deserialize, Serialize};

use crate::records::identity::NativeRecordId;

/// The group-to-step and step-to-carrier links read from one Design stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Wire")]
pub(crate) struct DesignNewComponent {
    pub(crate) id: String,
    pub(crate) byte_offset: u64,
    pub(crate) record_index: u32,
    pub(crate) step_record_index: u32,
    pub(crate) step_byte_offset: u64,
    pub(crate) occurrence_record_index: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    id: String,
    byte_offset: u64,
    record_index: u32,
    step_record_index: u32,
    step_byte_offset: u64,
    occurrence_record_index: u32,
}

impl DesignNewComponent {
    pub(crate) fn try_new(
        id: String,
        byte_offset: u64,
        record_index: u32,
        step_record_index: u32,
        step_byte_offset: u64,
        occurrence_record_index: u32,
    ) -> Result<Self, String> {
        NativeRecordId::try_f3d_new(id.clone(), "design-new-component", byte_offset)?;
        if [record_index, step_record_index, occurrence_record_index].contains(&0)
            || record_index == step_record_index
            || record_index == occurrence_record_index
            || step_record_index == occurrence_record_index
        {
            return Err("new-component group has invalid links or offsets".into());
        }
        Ok(Self {
            id,
            byte_offset,
            record_index,
            step_record_index,
            step_byte_offset,
            occurrence_record_index,
        })
    }
}

impl TryFrom<Wire> for DesignNewComponent {
    type Error = String;

    fn try_from(wire: Wire) -> Result<Self, Self::Error> {
        Self::try_new(
            wire.id,
            wire.byte_offset,
            wire.record_index,
            wire.step_record_index,
            wire.step_byte_offset,
            wire.occurrence_record_index,
        )
    }
}
