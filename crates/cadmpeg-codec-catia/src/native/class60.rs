// SPDX-License-Identifier: Apache-2.0
//! Complete class-0x60 counted allocation-reference vectors.

#[cfg(test)]
use crate::native::test_only::require_ordered_records_named;
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};

use super::CatiaAllocationReferenceEncoding;
use crate::native::projection::native_allocation_reference_encoding;
use crate::wire::bytes::allocation_reference;
use crate::wire::records::{ConsolidatedFamily, ConsolidatedRawFrame, ConsolidatedRecord};

/// One source-local allocation reference with its addressing form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Class60Reference {
    pub(super) value: u32,
    pub(super) encoding: CatiaAllocationReferenceEncoding,
}

/// A complete counted reference list; the frame preserves each token's exact width.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Class60Wire")]
pub(crate) struct CatiaConsolidatedClass60Record {
    pub(super) id: String,
    pub(super) source_index: u64,
    pub(super) source_offset: u64,
    pub(super) frame: ConsolidatedRawFrame<u64>,
    pub(super) references: Vec<Class60Reference>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Class60Wire {
    id: String,
    source_index: u64,
    source_offset: u64,
    frame: ConsolidatedRawFrame<u64>,
    references: Vec<Class60Reference>,
}

impl TryFrom<Class60Wire> for CatiaConsolidatedClass60Record {
    type Error = &'static str;
    fn try_from(wire: Class60Wire) -> Result<Self, Self::Error> {
        if !valid_payload(&wire.frame.payload, &wire.references) {
            return Err("class-0x60 reference vector does not match its complete frame");
        }
        Ok(Self {
            id: wire.id,
            source_index: wire.source_index,
            source_offset: wire.source_offset,
            frame: wire.frame,
            references: wire.references,
        })
    }
}

fn valid_payload(payload: &[u8], references: &[Class60Reference]) -> bool {
    if payload.len() > usize::from(u8::MAX) {
        return false;
    }
    let Some(count) = payload.first().and_then(|lead| lead.checked_sub(0x80)) else {
        return false;
    };
    if usize::from(count) != references.len() {
        return false;
    }
    let mut at = 1;
    for expected in references {
        let Some(reference) = allocation_reference(payload, &mut at) else {
            return false;
        };
        if reference.value != expected.value
            || native_allocation_reference_encoding(reference.encoding) != expected.encoding
        {
            return false;
        }
    }
    at == payload.len()
}

pub(super) fn records(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    records: &[ConsolidatedRecord],
) -> Result<Vec<CatiaConsolidatedClass60Record>, CodecError> {
    super::collect_consolidated_raw_records(
        ctx,
        bytes,
        records,
        (ConsolidatedFamily::B, 0x60, None, "class60-record"),
        |payload| {
            if payload.len() > usize::from(u8::MAX) {
                return None;
            }
            let count = payload.first().and_then(|lead| lead.checked_sub(0x80))?;
            let mut references = Vec::with_capacity(usize::from(count));
            let mut at = 1;
            for _ in 0..count {
                let reference = allocation_reference(payload, &mut at)?;
                references.push(Class60Reference {
                    value: reference.value,
                    encoding: native_allocation_reference_encoding(reference.encoding),
                });
            }
            (at == payload.len()).then_some(references)
        },
        |id, source_index, source_offset, frame, references| {
            Ok(CatiaConsolidatedClass60Record {
                id,
                source_index,
                source_offset,
                frame,
                references,
            })
        },
    )
}

#[cfg(test)]
pub(super) fn validate(
    records: &[CatiaConsolidatedClass60Record],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records_named(
        records,
        |_, record| super::consolidated_id("class60-record", record.frame.pos),
        |record| (&record.id, (record.source_index, record.source_offset)),
        |record| !valid_payload(&record.frame.payload, &record.references),
        |id| format!("class-0x60 record `{id}` has an invalid counted reference vector"),
    )
}

#[cfg(test)]
mod tests;
