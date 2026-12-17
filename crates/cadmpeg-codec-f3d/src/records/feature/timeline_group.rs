// SPDX-License-Identifier: Apache-2.0
//! A timeline group: a display grouping of timeline items.

use serde::{Deserialize, Serialize};

use crate::records::identity::NativeRecordId;

/// The ordinal, member items, and label of one timeline group record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Wire")]
pub(crate) struct DesignTimelineGroup {
    pub(crate) id: String,
    pub(crate) byte_offset: u64,
    pub(crate) record_index: u32,
    /// Position of the group among the groups of its timeline, or of its
    /// containing group.
    pub(crate) ordinal: u32,
    /// The record indices of the member items, in stored order.
    pub(crate) members: Vec<u32>,
    /// The display name, empty where the group stores none.
    pub(crate) label: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    id: String,
    byte_offset: u64,
    record_index: u32,
    ordinal: u32,
    members: Vec<u32>,
    label: String,
}

impl DesignTimelineGroup {
    pub(crate) fn try_new(
        id: String,
        byte_offset: u64,
        record_index: u32,
        ordinal: u32,
        members: Vec<u32>,
        label: String,
    ) -> Result<Self, String> {
        NativeRecordId::try_f3d_new(id.clone(), "design-timeline-group", byte_offset)?;
        let mut distinct = members.clone();
        distinct.sort_unstable();
        distinct.dedup();
        if record_index == 0
            || ordinal == 0
            || members.is_empty()
            || distinct.len() != members.len()
            || distinct.contains(&0)
            || distinct.contains(&record_index)
        {
            return Err("timeline group has an invalid ordinal or member run".into());
        }
        Ok(Self {
            id,
            byte_offset,
            record_index,
            ordinal,
            members,
            label,
        })
    }
}

impl TryFrom<Wire> for DesignTimelineGroup {
    type Error = String;

    fn try_from(wire: Wire) -> Result<Self, Self::Error> {
        Self::try_new(
            wire.id,
            wire.byte_offset,
            wire.record_index,
            wire.ordinal,
            wire.members,
            wire.label,
        )
    }
}
