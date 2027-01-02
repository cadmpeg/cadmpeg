// SPDX-License-Identifier: Apache-2.0
//! Features that copy another feature.

use cadmpeg_core::bytes::find_iter;
use cadmpeg_core::decode::exactly_one;
use cadmpeg_ir::scalar::FiniteVector;

use super::section_frames::{feature_placement, feature_record, plane_id};
use crate::{psb, scalar};

/// A feature whose record holds a copy row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureCopy {
    pub(crate) feature_id: u32,
    /// The feature that the record names as its source.
    pub(crate) source: Option<u32>,
    /// The geometry that the mirror instruction of the record names.
    pub(crate) plane: Option<u32>,
    /// The images of the three axes, then of the origin, that the one readable
    /// copy row gives.
    pub(crate) transform: Option<FiniteVector<12>>,
}

/// The positional feature records of a `FeatDefs` payload that hold a copy row.
pub(crate) fn copies(payload: &[u8], cache: &scalar::ScalarCache) -> Vec<FeatureCopy> {
    (0..payload.len())
        .filter_map(|offset| {
            let (feature_id, fields) = feature_record(payload, offset)?;
            let record = fields.get(..next_record(fields))?;
            let copy = feature_placement(offset, record, cache)?.copy?;
            Some(FeatureCopy {
                feature_id,
                source: source(record),
                plane: mirror_plane(record),
                transform: copy.decoded_values,
            })
        })
        .collect()
}

/// The offset of the model fields of the next feature record, or the length.
fn next_record(fields: &[u8]) -> usize {
    find_iter(fields, b"\xf6\x02")
        .find(|offset| {
            offset
                .checked_add(2)
                .and_then(|group| fields.get(group))
                .is_some_and(|group| matches!(group, 0xe1 | 0xe3))
        })
        .unwrap_or(fields.len())
}

/// The feature of the one source reference of a record.
fn source(record: &[u8]) -> Option<u32> {
    const REFERENCE: &[u8] = b"\xe3\xc0\xab\xcd";
    let reference = exactly_one(find_iter(record, REFERENCE))?;
    let fields = record
        .get(reference.checked_add(REFERENCE.len())?..)?
        .strip_prefix(b"\xe3")?;
    let (start, close) = if fields.starts_with(b"\xe0\x01feat_id\0") {
        (
            b"\xe0\x01feat_id\0".len(),
            b"\xe0\x00ref_model_info\0\xe1".as_slice(),
        )
    } else {
        (psb::skip_entity_ref(fields, 0)?, b"\xe1\0\0".as_slice())
    };
    let (feature, end) = plane_id(fields, start);
    fields.get(end..)?.starts_with(close).then_some(())?;
    feature
}

/// The first operand of the one type-98 instruction of a record.
fn mirror_plane(record: &[u8]) -> Option<u32> {
    exactly_one(find_iter(record, b"\xe3").filter_map(|open| {
        let row = psb::skip_entity_ref(record, open.checked_add(1)?)?;
        let operands = row.checked_add(4)?;
        (record.get(row..operands)? == b"\x62\x18\xf6\xf6").then_some(())?;
        let (geometry, second) = plane_id(record, operands);
        let (_, members) = plane_id(record, second);
        record
            .get(members..)?
            .starts_with(b"\0\0\x01\0")
            .then_some(())?;
        geometry
    }))
}

#[cfg(test)]
mod tests;
