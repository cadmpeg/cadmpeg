// SPDX-License-Identifier: Apache-2.0
//! Serialized CGM edge and endpoint allocation identities.

use super::allocation::AllocationJournal;
use crate::wire::bytes::{AllocationReference, AllocationReferenceEncoding};
use crate::wire::records::ConsolidatedFamily;
use cadmpeg_core::text::hex_number;

pub(crate) fn source_tag(
    source: Option<&cadmpeg_ir::SourceObjectAssociation>,
    kind: &str,
) -> Option<u64> {
    let source = source?;
    let prefix = format!("cgm-{kind}:");
    hex_number(source.object_id.as_str().strip_prefix(&prefix)?.as_bytes())
}

pub(crate) fn endpoint_address(
    journal: &AllocationJournal<'_>,
    origin: usize,
    value: u32,
    encoding: AllocationReferenceEncoding,
) -> Option<u64> {
    let record = journal.resolve_reference(origin, AllocationReference { value, encoding })?;
    if record.family() != ConsolidatedFamily::B || record.class() != 0x5d {
        return None;
    }
    let index = journal.index(record.source_index(), record.source_range().start)?;
    journal.absolute_address(index)
}
