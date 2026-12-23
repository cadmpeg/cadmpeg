// SPDX-License-Identifier: Apache-2.0
//! Synthetic Design streams with records of one more registered type.

use cadmpeg_core::decode::u64_from_index;

use crate::records::entity_header::BaseTypeGuid;
use crate::test_support::streams_fixture::design_metastream_with_records;

/// The Design stream and its `MetaStream` with `bodies` appended as records of
/// one more registered type. Each body is a complete record; its class tag is
/// set to the type row.
pub(crate) fn with_records(
    (mut bulk, meta): (Vec<u8>, Vec<u8>),
    (type_guid, version, module): (&str, u32, &str),
    bodies: &[(u64, Vec<u8>)],
) -> (Vec<u8>, Vec<u8>) {
    let parsed = crate::metastream::parse(&meta, "MetaStream.dat").unwrap();
    let mut records = parsed
        .records
        .iter()
        .map(|record| (record.entity_id, record.bulk_offset))
        .collect::<Vec<_>>();
    let tag = format!("{}", 256 + parsed.types.len());
    for (record, body) in bodies {
        let at = bulk.len();
        records.push((*record, u64_from_index(at)));
        bulk.extend_from_slice(body);
        bulk[at + 4..at + 7].copy_from_slice(tag.as_bytes());
    }
    let added = bodies.iter().map(|(record, _)| *record).collect::<Vec<_>>();
    let entities = parsed
        .types
        .iter()
        .map(|row| row.entities.values().copied().collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let mut types = parsed
        .types
        .iter()
        .zip(&entities)
        .map(|(row, entities)| {
            let base = match &row.base_type_guid {
                BaseTypeGuid::Guid { value, .. } => value.as_str(),
                BaseTypeGuid::Absent | BaseTypeGuid::EmptyRoot { .. } => "",
            };
            (
                row.type_guid.as_str(),
                base,
                row.version,
                row.module.as_str(),
                entities.as_slice(),
            )
        })
        .collect::<Vec<_>>();
    types.push((type_guid, "", version, module, added.as_slice()));
    let meta = design_metastream_with_records(&types, &records);
    (bulk, meta)
}
