// SPDX-License-Identifier: Apache-2.0
//! Complete counted class-0x61 allocation rosters and occurrence bits.

use crate::families::b2::records::packed_roster;
#[cfg(test)]
use crate::native::test_only::require_ordered_records_named;
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};

use crate::native::projection::native_allocation_reference_encoding;
use crate::native::CatiaAllocationReferenceEncoding;
use crate::wire::bytes::allocation_reference;
use crate::wire::records::{
    ConsolidatedFamily, ConsolidatedFrameFlag, ConsolidatedRawFrame, ConsolidatedRecord,
};

/// One source-local reference and its occurrence-aligned packed bit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Class61Member {
    pub(super) value: u32,
    pub(super) encoding: CatiaAllocationReferenceEncoding,
    pub(super) orientation_bit: bool,
}

/// A byte-closed counted roster; ownership and final member identities remain separate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Class61Wire")]
pub(crate) struct CatiaConsolidatedClass61Record {
    pub(super) id: String,
    pub(super) source_index: u64,
    pub(super) source_offset: u64,
    pub(super) frame: ConsolidatedRawFrame<u64>,
    pub(super) zero_prefix: bool,
    pub(super) roster_control: u8,
    pub(super) members: Vec<Class61Member>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Class61Wire {
    id: String,
    source_index: u64,
    source_offset: u64,
    frame: ConsolidatedRawFrame<u64>,
    zero_prefix: bool,
    roster_control: u8,
    members: Vec<Class61Member>,
}

fn valid_payload(record: &CatiaConsolidatedClass61Record) -> bool {
    if record.frame.flag != ConsolidatedFrameFlag::Flag03 {
        return false;
    }
    let Some(roster) = packed_roster(&record.frame.payload) else {
        return false;
    };
    if record.members.len() != roster.count
        || record.zero_prefix != roster.zero_prefix
        || record.roster_control != roster.control()
    {
        return false;
    }
    let mut at = 1;
    record.members.iter().enumerate().all(|(index, member)| {
        allocation_reference(&record.frame.payload, &mut at).is_some_and(|reference| {
            reference.value == member.value
                && native_allocation_reference_encoding(reference.encoding) == member.encoding
                && member.orientation_bit == roster.member_bit(index)
        })
    })
}

impl TryFrom<Class61Wire> for CatiaConsolidatedClass61Record {
    type Error = &'static str;

    fn try_from(wire: Class61Wire) -> Result<Self, Self::Error> {
        let record = Self {
            id: wire.id,
            source_index: wire.source_index,
            source_offset: wire.source_offset,
            frame: wire.frame,
            zero_prefix: wire.zero_prefix,
            roster_control: wire.roster_control,
            members: wire.members,
        };
        if !valid_payload(&record) {
            return Err("class-0x61 members or packed fields disagree with the complete frame");
        }
        Ok(record)
    }
}

pub(super) fn records(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    records: &[ConsolidatedRecord],
) -> Result<Vec<CatiaConsolidatedClass61Record>, CodecError> {
    super::collect_consolidated_raw_records(
        ctx,
        bytes,
        records,
        (
            ConsolidatedFamily::B,
            0x61,
            Some(ConsolidatedFrameFlag::Flag03),
            "class61-record",
        ),
        |payload| {
            let roster = packed_roster(payload)?;
            let mut members = Vec::with_capacity(roster.count);
            let mut at = 1;
            for index in 0..roster.count {
                let reference = allocation_reference(payload, &mut at)?;
                members.push(Class61Member {
                    value: reference.value,
                    encoding: native_allocation_reference_encoding(reference.encoding),
                    orientation_bit: roster.member_bit(index),
                });
            }
            Some((roster.zero_prefix, roster.control(), members))
        },
        |id, source_index, source_offset, frame, (zero_prefix, roster_control, members)| {
            Ok(CatiaConsolidatedClass61Record {
                id,
                source_index,
                source_offset,
                frame,
                zero_prefix,
                roster_control,
                members,
            })
        },
    )
}

#[cfg(test)]
pub(super) fn validate(
    records: &[CatiaConsolidatedClass61Record],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records_named(
        records,
        |_, record| super::consolidated_id("class61-record", record.frame.pos),
        |record| (&record.id, (record.source_index, record.source_offset)),
        |record| !valid_payload(record),
        |id| format!("class-0x61 record `{id}` has an invalid counted roster"),
    )
}

#[cfg(test)]
mod tests;
