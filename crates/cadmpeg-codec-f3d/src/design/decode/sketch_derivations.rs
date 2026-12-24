// SPDX-License-Identifier: Apache-2.0
//! Read the derivation records of the sketches: the projections, inclusions
//! and intersections of model geometry, and the sketch records they made.

use std::collections::HashMap;

use cadmpeg_core::decode::{bounded_len, u64_from_index, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::ContainerScan;
use crate::layout::sketch_derivation_prefix as prefix_v1;
use crate::layout::sketch_derivation_prefix_v4 as prefix_v4;
use crate::layout::sketch_derivation_result_map_prefix as result_map;
use crate::loss::F3dLossCode;
use crate::metastream::IndexedRecordOffsets;
use crate::records::sketch_geometry::SketchDerivation;

use super::meta::DesignPrimaryFrame;
use super::sketch::{decode_sketch_streams_with_frames, take_local_sketch_reference};
use super::text::design_record_id;

const DERIVATION_TYPE: &str = "F1451EC8-11A4-4952-84ED-5AB7C13E2E83";
const RESULT_MAP_TYPE: &str = "CA72DD8E-2861-4DDD-9721-03039B5FB113";
const SKETCH_SCOPE_TYPE: &str = "8DA771B7-52ED-42FC-94E2-2353FE141373";
const SOURCE_SELECTION_TYPE: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";

/// The bytes that close a result map.
const RESULT_MAP_CLOSE: [u8; 8] = [1, 0, 0, 0, 0, 0, 0, 0];

/// The fields of a derivation record, before its references are checked.
#[derive(Debug, PartialEq)]
struct Parsed {
    projected: bool,
    kind: u32,
    result_map: u32,
    sketch: u32,
    source: u32,
}

/// The frames of one Design stream by record index.
struct Frames<'f, 'a>(HashMap<u64, &'f DesignPrimaryFrame<'a>>);

impl<'f, 'a> Frames<'f, 'a> {
    fn new(frames: &'f [DesignPrimaryFrame<'a>]) -> Self {
        Self(
            frames
                .iter()
                .map(|frame| (frame.entity_id, frame))
                .collect(),
        )
    }

    /// The primary members of record `index`, where its type is `guid`.
    fn members<'b>(&self, bytes: &'b [u8], index: u32, guid: &str) -> Option<&'b [u8]> {
        let frame = self.0.get(&u64::from(index))?;
        frame
            .design_type
            .type_guid
            .as_str()
            .eq_ignore_ascii_case(guid)
            .then(|| bytes.get(frame.start..frame.member_end))
            .flatten()
    }
}

/// A local reference whose inline type, where it stores one, is `guid`.
fn reference(payload: &[u8], cursor: &mut usize, guid: &str) -> Option<u32> {
    let (target, inline) = take_local_sketch_reference(payload, cursor)?;
    inline
        .is_none_or(|inline| inline.eq_ignore_ascii_case(guid))
        .then_some(target)
}

/// A local reference of any type.
fn any_reference(payload: &[u8], cursor: &mut usize) -> Option<u32> {
    take_local_sketch_reference(payload, cursor).map(|(target, _)| target)
}

fn u8_at(payload: &[u8], cursor: &mut usize) -> Option<u8> {
    let value = *payload.get(*cursor)?;
    *cursor += 1;
    Some(value)
}

fn u32_at(payload: &[u8], cursor: &mut usize) -> Option<u32> {
    let value = View::u32_le_at(payload, *cursor)?;
    *cursor += 4;
    Some(value)
}

fn f64_at(payload: &[u8], cursor: &mut usize) -> Option<f64> {
    let value = View::f64_le_at(payload, *cursor)?;
    *cursor += 8;
    Some(value)
}

/// The fields of the derivation record `payload` of class version `version`.
fn parse_derivation(payload: &[u8], version: u32) -> Option<Parsed> {
    let zero_run = |at: usize| payload.get(at..at + 10) == Some(&[0; 10][..]);
    let (flag_at, mut cursor) = match version {
        1 if zero_run(prefix_v1::ZERO_RUN) => (prefix_v1::PROJECTION_FLAG, prefix_v1::LEN),
        4 if zero_run(prefix_v4::ZERO_RUN)
            && payload
                .get(prefix_v4::LEADING_FLAG)
                .is_some_and(|flag| *flag <= 1)
            && payload.get(prefix_v4::ZERO_PAIR..prefix_v4::PROJECTION_FLAG) == Some(&[0; 2]) =>
        {
            (prefix_v4::PROJECTION_FLAG, prefix_v4::LEN)
        }
        _ => return None,
    };
    let projected = match *payload.get(flag_at)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let result_map = reference(payload, &mut cursor, RESULT_MAP_TYPE)?;
    if version == 4 {
        if u8_at(payload, &mut cursor)? > 1 {
            return None;
        }
        f64_at(payload, &mut cursor)?;
    }
    let kind = u32_at(payload, &mut cursor)?;
    let sketch = reference(payload, &mut cursor, SKETCH_SCOPE_TYPE)?;
    let source = reference(payload, &mut cursor, SOURCE_SELECTION_TYPE)?;
    let epoch = u32_at(payload, &mut cursor)?;
    if !f64_at(payload, &mut cursor)?.is_finite() {
        return None;
    }
    if View::u32_le_at(payload, cursor) == Some(epoch) {
        cursor += 4;
    }
    any_reference(payload, &mut cursor)?;
    match payload.get(cursor..cursor + 3)? {
        [0, 0, _] => cursor += 2,
        [1, 0, 0] | [1, 1, 0 | 1] => cursor += 3,
        _ => return None,
    }
    any_reference(payload, &mut cursor)?;
    if u8_at(payload, &mut cursor)? != 0
        || reference(payload, &mut cursor, SKETCH_SCOPE_TYPE)? != sketch
        || cursor != payload.len()
    {
        return None;
    }
    Some(Parsed {
        projected,
        kind,
        result_map,
        sketch,
        source,
    })
}

/// The result record indexes of the result map `payload`, in stored order,
/// with `None` for an entry with all bits set.
fn parse_result_map(payload: &[u8]) -> Option<Vec<Option<u32>>> {
    if payload.get(result_map::ZERO_RUN..result_map::RESULT_COUNT) != Some(&[0; 10][..]) {
        return None;
    }
    let count = View::u32_le_at(payload, result_map::RESULT_COUNT)?;
    let count = bounded_len(
        u64::from(count),
        19,
        payload.len().checked_sub(result_map::LEN)?,
    )?;
    let mut cursor = result_map::LEN;
    let mut results = Vec::with_capacity(count);
    for _ in 0..count {
        any_reference(payload, &mut cursor)?;
        let result = View::u64_le_at(payload, cursor)?;
        cursor += 8;
        results.push(match result {
            u64::MAX => None,
            index => Some(u32::try_from(index).ok()?),
        });
    }
    (payload.get(cursor..) == Some(&RESULT_MAP_CLOSE[..])).then_some(results)
}

fn decode_stream(
    bytes: &[u8],
    stream: &str,
    frames: &[DesignPrimaryFrame<'_>],
    losses: &mut Vec<LossNote>,
) -> Vec<SketchDerivation> {
    let by_index = Frames::new(frames);
    let mut out = Vec::new();
    let mut undecoded = Vec::new();
    let headers = std::cell::LazyCell::new(|| IndexedRecordOffsets::build(bytes));
    for frame in frames.iter().filter(|frame| {
        frame
            .design_type
            .type_guid
            .as_str()
            .eq_ignore_ascii_case(DERIVATION_TYPE)
    }) {
        let decoded = (|| {
            let index = u32::try_from(frame.entity_id).ok()?;
            let payload = bytes.get(frame.start..frame.member_end)?;
            let parsed = parse_derivation(payload, frame.design_type.version)?;
            let mut results =
                parse_result_map(by_index.members(bytes, parsed.result_map, RESULT_MAP_TYPE)?)?;
            // An index that no indexed header carries names no result.
            for result in &mut results {
                *result = result.filter(|index| headers.contains_index(*index));
            }
            by_index.members(bytes, parsed.sketch, SKETCH_SCOPE_TYPE)?;
            by_index.members(bytes, parsed.source, SOURCE_SELECTION_TYPE)?;
            Some(SketchDerivation {
                id: design_record_id(stream, ":sketch-derivation#", u64_from_index(frame.start)),
                record_index: index,
                byte_offset: u64_from_index(frame.start),
                version: frame.design_type.version,
                projected: parsed.projected,
                kind: parsed.kind,
                sketch_reference: parsed.sketch,
                source_reference: parsed.source,
                results,
                resolved_source: None,
                resolved_sketch_source: None,
                sibling_candidates: Vec::new(),
                sibling_occurrence_records: Vec::new(),
                assumed_source: None,
            })
        })();
        match decoded {
            Some(derivation) => out.push(derivation),
            None => undecoded.push(frame.entity_id),
        }
    }
    if let Some(first) = undecoded.first() {
        losses.push(F3dLossCode::SketchDerivationUndecoded.note(format!(
            "{} sketch derivation record(s) in {stream}, first record {first}, do not decode; the sketch records they made stay free entities.",
            undecoded.len()
        )));
    }
    out
}

/// The sketch derivation records of every Design stream of `scan`.
pub(crate) fn decode_sketch_derivations(
    scan: &ContainerScan,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<SketchDerivation>, CodecError> {
    decode_sketch_streams_with_frames(scan, |bytes, _, stream, frames| {
        Ok(decode_stream(bytes, stream, frames, losses))
    })
}

#[cfg(test)]
mod tests;
