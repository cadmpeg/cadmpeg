// SPDX-License-Identifier: Apache-2.0
//! UUID frames and the nonempty record set they intersect.

use crate::container::Container;
use cadmpeg_core::nonempty::NonEmpty;
use cadmpeg_core::CodecError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Canonical UUID text spanning one or more contiguous bounded OM records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::native) struct ObjectUuidValue {
    /// Globally unique value identity.
    pub(in crate::native) id: String,
    /// Zero-based indexed-section ordinal within the container.
    pub(in crate::native) section_ordinal: u32,
    /// Exact UUID text.
    pub(in crate::native) uuid: crate::canonical_uuid::CanonicalUuid<String>,
    /// Bounded OM records intersected by the complete UUID frame.
    #[serde(
        serialize_with = "serialize_records",
        deserialize_with = "deserialize_records"
    )]
    pub(in crate::native) records: NonEmpty<String>,
    /// Directory entry containing the OM section.
    pub(in crate::native) source_entry: String,
    /// Absolute file offset of the `03 26` marker.
    pub(in crate::native) source_offset: u64,
}

fn serialize_records<S: Serializer>(
    records: &NonEmpty<String>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(records.iter())
}

fn deserialize_records<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<NonEmpty<String>, D::Error> {
    NonEmpty::from_admitted_vec(Vec::<String>::deserialize(deserializer)?).ok_or_else(|| {
        serde::de::Error::custom("records must contain at least one intersected record")
    })
}

/// Decode canonical UUID frames across the contiguous storage of ID-bounded
/// OM records. A value retains every physical record intersected by its frame.
pub(in crate::native) fn object_uuid_values(
    container: &Container,
) -> Result<Vec<ObjectUuidValue>, CodecError> {
    const FRAME_LEN: usize = 2 + 36 + 1;
    let mut values = Vec::new();
    for (section_ordinal, (entry, section)) in
        container.indexed_om_sections().into_iter().enumerate()
    {
        let Some(records) = section.as_fixed() else {
            continue;
        };
        let Some(first) = records.first() else {
            continue;
        };
        let Some(last) = records.last() else {
            continue;
        };
        if !crate::native::features::surface_allocation::check_byte_adjacent(records.iter().map(
            |record| {
                Ok::<_, ()>((
                    cadmpeg_core::decode::u64_from_index(record.offset),
                    cadmpeg_core::decode::u64_from_index(record.bytes.len()),
                ))
            },
        )) {
            continue;
        }
        let Some(end) = last.offset.checked_add(last.bytes.len()) else {
            continue;
        };
        let Some((entry_offset, _)) = entry.file_span() else {
            continue;
        };
        let Ok(entry_offset_usize) = usize::try_from(entry_offset) else {
            continue;
        };
        let Some(storage_start) = entry_offset_usize.checked_add(first.offset) else {
            continue;
        };
        let Some(storage_end) = entry_offset_usize.checked_add(end) else {
            continue;
        };
        let Some(storage) = container.data.get(storage_start..storage_end) else {
            continue;
        };
        let section_ordinal_u32 = u32::try_from(section_ordinal)
            .map_err(|_| CodecError::malformed("NX OM UUID section ordinal overflows u32"))?;
        for value in crate::om::uuid_string_values(storage, first.offset) {
            let Some(frame_end) = value.offset.checked_add(FRAME_LEN) else {
                continue;
            };

            let start = records.partition_point(|record| {
                record
                    .offset
                    .checked_add(record.bytes.len())
                    .is_some_and(|record_end| record_end <= value.offset)
            });
            let mut record_ids = Vec::new();
            for (record_ordinal, record) in records.iter().enumerate().skip(start) {
                if record.offset >= frame_end {
                    break;
                }
                if record
                    .offset
                    .checked_add(record.bytes.len())
                    .is_none_or(|record_end| value.offset >= record_end)
                {
                    continue;
                }

                record_ids.push(format!(
                    "nx:om-record-directory-{section_ordinal}:entry#{record_ordinal}"
                ));
            }
            let Some(records) = NonEmpty::from_admitted_vec(record_ids) else {
                continue;
            };
            let Some(source_offset) =
                entry_offset.checked_add(cadmpeg_core::decode::u64_from_index(value.offset))
            else {
                continue;
            };

            let id = format!(
                "nx:om-object-uuid-values-{section_ordinal}:value#{}",
                value.offset
            );
            let uuid = crate::canonical_uuid::CanonicalUuid::new(value.value.as_str().to_owned())
                .map_err(|error| CodecError::InvalidInput(error.to_owned()))?;
            let source_entry = entry.name.clone();
            values.push(ObjectUuidValue {
                id,
                section_ordinal: section_ordinal_u32,
                uuid,
                records,
                source_entry,
                source_offset,
            });
        }
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::ObjectUuidValue;
    use crate::test_support::test_wire::{assert_canonical_wire, assert_rejects_edit};

    #[test]
    fn uuid_records_preserve_order_and_reject_empty_ownership() {
        let json = r#"{"id":"u","section_ordinal":0,"uuid":"00000000-0000-0000-0000-000000000000","records":["record#1","record#2"],"source_entry":"om","source_offset":10}"#;
        assert_canonical_wire::<ObjectUuidValue>(json);
        assert_rejects_edit::<ObjectUuidValue>(
            json,
            "/records",
            cadmpeg_core::json!([]),
            "records",
        );
    }
}
