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

/// The class-`5d` vertex record that the edge end `reference` of the record
/// `origin` names by allocation address.
pub(crate) fn vertex_record<'a>(
    journal: &AllocationJournal<'a>,
    origin: usize,
    reference: AllocationReference,
) -> Option<&'a ConsolidatedRecord> {
    journal
        .resolve_reference(origin, reference)
        .filter(|record| record.family() == ConsolidatedFamily::B && record.class() == 0x5d)
}

pub(crate) fn endpoint_address(
    journal: &AllocationJournal<'_>,
    origin: usize,
    value: u32,
    encoding: AllocationReferenceEncoding,
) -> Option<u64> {
    let record = vertex_record(journal, origin, AllocationReference { value, encoding })?;
    let index = journal.index(record.source_index(), record.source_range().start)?;
    journal.absolute_address(index)
}
