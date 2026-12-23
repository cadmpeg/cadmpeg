// SPDX-License-Identifier: Apache-2.0
//! Serialized CGM edge and endpoint allocation identities.

use super::allocation::AllocationJournal;
use crate::wire::bytes::{AllocationReference, AllocationReferenceEncoding};
use crate::wire::records::{ConsolidatedFamily, ConsolidatedRecord};

pub(crate) fn source_tag(
    source: Option<&cadmpeg_ir::SourceObjectAssociation>,
    kind: &str,
) -> Option<u64> {
    let source = source?;
    let prefix = format!("cgm-{kind}:");
    u64::from_str_radix(source.object_id.as_str().strip_prefix(&prefix)?, 16).ok()
}

pub(crate) fn endpoint_address(
    journal: &AllocationJournal<'_>,
    origin: usize,
    value: u32,
    encoding: AllocationReferenceEncoding,
) -> Option<u64> {
    let record = journal
        .resolve_reference_with_tagged_child(origin, AllocationReference { value, encoding })?;
    vertex_address(journal, record)
}

/// The absolute allocation address of a `b2 03 5d` vertex record.
pub(crate) fn vertex_address(
    journal: &AllocationJournal<'_>,
    record: &ConsolidatedRecord,
) -> Option<u64> {
    if record.family() != ConsolidatedFamily::B || record.class() != 0x5d {
        return None;
    }
    let index = journal.index(record.source_index(), record.source_range().start)?;
    journal.absolute_address(index)
}
