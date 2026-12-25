// SPDX-License-Identifier: Apache-2.0
//! The `MetaStream` that indexes the records of one generated segment
//! (f3d.md §1.4).

use std::collections::BTreeSet;

use cadmpeg_core::CodecError;

use super::presentation::GeneratedDesignType;
use super::records::{native_lp_ascii, native_lp_utf16};
use crate::metastream::RecordIndexEntry;

/// The asset GUID of a segment that names no asset.
const NO_ASSET_GUID: &str = "00000000-0000-0000-0000-000000000000";

const SERIALIZER_MAGIC: u32 = 1234;

/// What the header of a segment states.
pub(super) struct SegmentHeader {
    /// The segment's short name.
    pub(super) name: &'static str,
    pub(super) id: u32,
    /// The three words after the serializer magic.
    pub(super) generation: [u32; 3],
    /// The segment's full type name.
    pub(super) type_name: &'static str,
    pub(super) type_code: u32,
}

/// The parts of a `MetaStream`, with each index in ascending offset order.
pub(super) struct GeneratedMetaStream<'a> {
    pub(super) header: SegmentHeader,
    pub(super) types: &'a [GeneratedDesignType],
    pub(super) named: &'a [u32],
    pub(super) primary: &'a [RecordIndexEntry],
    pub(super) secondary: &'a [RecordIndexEntry],
    pub(super) next_entity: u64,
}

impl GeneratedMetaStream<'_> {
    /// The stream, with an empty version-context list and an empty property
    /// block.
    pub(super) fn encode(&self) -> Result<Vec<u8>, CodecError> {
        let mut out = Vec::new();
        native_lp_ascii(&mut out, self.header.name)?;
        out.extend_from_slice(&self.header.id.to_le_bytes());
        native_lp_utf16(&mut out, NO_ASSET_GUID)?;
        out.extend_from_slice(&SERIALIZER_MAGIC.to_le_bytes());
        for word in self.header.generation {
            out.extend_from_slice(&word.to_le_bytes());
        }
        native_lp_ascii(&mut out, self.header.type_name)?;
        native_lp_ascii(&mut out, "Fusion")?;
        out.extend_from_slice(&self.header.type_code.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());

        write_count(&mut out, self.types.len(), "type table")?;
        let mut registered = BTreeSet::new();
        for row in self.types {
            native_lp_ascii(&mut out, row.type_guid.as_str())?;
            let base = row.base_type_guid.as_ref();
            native_lp_ascii(&mut out, base.map_or("", |guid| guid.as_str()))?;
            out.extend_from_slice(&row.version.to_le_bytes());
            if crate::bytes::is_guid_relaxed(&row.module) {
                return Err(CodecError::NotImplemented(format!(
                    "Design type module name is GUID-shaped: {}",
                    row.module
                )));
            }
            native_lp_ascii(&mut out, &row.module)?;
            write_count(&mut out, row.entity_ids.len(), "type row")?;
            for id in &row.entity_ids {
                out.extend_from_slice(&id.to_le_bytes());
            }
            registered.extend(row.entity_ids.iter().copied());
        }

        write_count(&mut out, self.named.len(), "named-entity list")?;
        for id in self.named {
            out.extend_from_slice(&u64::from(*id).to_le_bytes());
        }
        let indexed = write_index(
            &mut out,
            self.primary,
            "primary",
            (&registered, "type registration"),
        )?;
        write_index(
            &mut out,
            self.secondary,
            "secondary",
            (&indexed, "primary index entry"),
        )?;
        out.extend_from_slice(&self.next_entity.to_le_bytes());
        out.extend_from_slice(&[0; 8]);
        Ok(out)
    }
}

/// Write one record index and return the records it holds. Each record is one
/// of `admitted`, whose second part names what the others lack.
fn write_index(
    out: &mut Vec<u8>,
    entries: &[RecordIndexEntry],
    index: &str,
    (admitted, requirement): (&BTreeSet<u64>, &str),
) -> Result<BTreeSet<u64>, CodecError> {
    write_count(out, entries.len(), "record index")?;
    if !entries.is_sorted_by(|before, after| before.bulk_offset < after.bulk_offset) {
        return Err(CodecError::malformed(format_args!(
            "generated Design {index} offsets are not strictly increasing"
        )));
    }
    let mut indexed = BTreeSet::new();
    for entry in entries {
        if !admitted.contains(&entry.entity_id) {
            return Err(CodecError::malformed(format_args!(
                "generated Design {index} entity {} has no {requirement}",
                entry.entity_id
            )));
        }
        if !indexed.insert(entry.entity_id) {
            return Err(CodecError::malformed(format_args!(
                "generated Design {index} entity {} is indexed more than once",
                entry.entity_id
            )));
        }
        out.extend_from_slice(&entry.entity_id.to_le_bytes());
        out.extend_from_slice(&entry.bulk_offset.to_le_bytes());
    }
    Ok(indexed)
}

fn write_count(out: &mut Vec<u8>, length: usize, run: &str) -> Result<(), CodecError> {
    let count = u32::try_from(length).map_err(|_| {
        CodecError::NotImplemented(format!(
            "a Design MetaStream {run} exceeds u32::MAX entries"
        ))
    })?;
    out.extend_from_slice(&count.to_le_bytes());
    Ok(())
}
