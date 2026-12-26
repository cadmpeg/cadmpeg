// SPDX-License-Identifier: Apache-2.0
//! Exact source scope and wire fields of GROUP records.

use super::ParasolidGroupRecord;
use crate::parasolid::StreamKind;
use cadmpeg_parasolid::deltas::group::GroupReferenceStatus;
use cadmpeg_parasolid::records::group::GroupSelector;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::native) enum GroupOrigin {
    Plain {
        stream_ordinal: u32,
    },
    Partition {
        stream_ordinal: u32,
    },
    Deltas {
        stream_ordinal: u32,
        partition_stream_ordinal: Option<u32>,
        linked_reference_status: GroupReferenceStatus,
    },
}
impl GroupOrigin {
    pub(in crate::native) fn stream_ordinal(self) -> u32 {
        match self {
            Self::Plain { stream_ordinal }
            | Self::Partition { stream_ordinal }
            | Self::Deltas { stream_ordinal, .. } => stream_ordinal,
        }
    }
    pub(in crate::native) fn stream_kind(self) -> StreamKind {
        match self {
            Self::Plain { .. } => StreamKind::Plain,
            Self::Partition { .. } => StreamKind::Partition,
            Self::Deltas { .. } => StreamKind::Deltas,
        }
    }
    pub(in crate::native) fn partition_stream_ordinal(self) -> Option<u32> {
        match self {
            Self::Plain { .. } => None,
            Self::Partition { stream_ordinal } => Some(stream_ordinal),
            Self::Deltas {
                partition_stream_ordinal,
                ..
            } => partition_stream_ordinal,
        }
    }
    fn linked_reference_status(self) -> Option<GroupReferenceStatus> {
        match self {
            Self::Plain { .. } | Self::Partition { .. } => None,
            Self::Deltas {
                linked_reference_status,
                ..
            } => Some(linked_reference_status),
        }
    }
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(Serialize))]
pub(super) struct GroupWire {
    id: String,
    stream_ordinal: u32,
    stream_kind: StreamKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_partition_stream_ordinal"
    )]
    partition_stream_ordinal: Option<u32>,
    xmt: u32,
    node_id: u32,
    references: Vec<u32>,
    selector: GroupSelector,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_linked_reference_status"
    )]
    linked_reference_status: Option<GroupReferenceStatus>,
    byte_len: u64,
    inflated_offset: u64,
}
#[derive(Serialize)]
struct GroupRef<'a> {
    id: &'a str,
    stream_ordinal: u32,
    stream_kind: StreamKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    partition_stream_ordinal: Option<u32>,
    xmt: u32,
    node_id: u32,
    references: &'a [u32],
    selector: GroupSelector,
    #[serde(skip_serializing_if = "Option::is_none")]
    linked_reference_status: Option<GroupReferenceStatus>,
    byte_len: u64,
    inflated_offset: u64,
}

impl Serialize for ParasolidGroupRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        GroupRef {
            id: &self.id,
            stream_ordinal: self.origin.stream_ordinal(),
            stream_kind: self.origin.stream_kind(),
            partition_stream_ordinal: self.origin.partition_stream_ordinal(),
            xmt: self.xmt,
            node_id: self.node_id,
            references: &self.references,
            selector: self.selector,
            linked_reference_status: self.origin.linked_reference_status(),
            byte_len: self.byte_len,
            inflated_offset: self.inflated_offset,
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
impl From<ParasolidGroupRecord> for GroupWire {
    fn from(value: ParasolidGroupRecord) -> Self {
        Self {
            id: value.id,
            stream_ordinal: value.origin.stream_ordinal(),
            stream_kind: value.origin.stream_kind(),
            partition_stream_ordinal: value.origin.partition_stream_ordinal(),
            xmt: value.xmt,
            node_id: value.node_id,
            references: value.references.to_vec(),
            selector: value.selector,
            linked_reference_status: value.origin.linked_reference_status(),
            byte_len: value.byte_len,
            inflated_offset: value.inflated_offset,
        }
    }
}
impl TryFrom<GroupWire> for ParasolidGroupRecord {
    type Error = &'static str;
    fn try_from(wire: GroupWire) -> Result<Self, Self::Error> {
        let origin = match wire.stream_kind {
            StreamKind::Plain => {
                if wire.partition_stream_ordinal.is_some() {
                    return Err("partition_stream_ordinal: absent for a plain primary stream");
                }
                if wire.linked_reference_status.is_some() {
                    return Err("linked_reference_status: absent in primary GROUP records");
                }
                GroupOrigin::Plain {
                    stream_ordinal: wire.stream_ordinal,
                }
            }
            StreamKind::Partition if wire.partition_stream_ordinal == Some(wire.stream_ordinal) => {
                if wire.linked_reference_status.is_some() {
                    return Err("linked_reference_status: absent in primary GROUP records");
                }
                GroupOrigin::Partition {
                    stream_ordinal: wire.stream_ordinal,
                }
            }
            StreamKind::Deltas => GroupOrigin::Deltas {
                stream_ordinal: wire.stream_ordinal,
                partition_stream_ordinal: wire.partition_stream_ordinal,
                linked_reference_status: wire
                    .linked_reference_status
                    .ok_or("linked_reference_status: required for Deltas GROUP records")?,
            },
            StreamKind::Partition => {
                return Err("partition_stream_ordinal: a partition owns its stream namespace")
            }
            StreamKind::Preview => {
                return Err("stream_kind: GROUP requires a primary or deltas stream")
            }
        };
        let references = wire
            .references
            .try_into()
            .map_err(|_| "references: GROUP requires five entries")?;
        if !cadmpeg_parasolid::records::group::valid_group_references(&references) {
            return Err("references: GROUP requires nonzero targets and a non-null part owner");
        }
        Ok(Self {
            id: wire.id,
            origin,
            xmt: wire.xmt,
            node_id: wire.node_id,
            references,
            selector: wire.selector,
            byte_len: wire.byte_len,
            inflated_offset: wire.inflated_offset,
        })
    }
}

cadmpeg_core::named_optional_field!(
    deserialize_partition_stream_ordinal,
    u32,
    "partition_stream_ordinal"
);
cadmpeg_core::named_optional_field!(
    deserialize_linked_reference_status,
    GroupReferenceStatus,
    "linked_reference_status"
);
