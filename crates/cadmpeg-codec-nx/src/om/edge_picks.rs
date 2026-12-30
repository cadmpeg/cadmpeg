// SPDX-License-Identifier: Apache-2.0
//! The edges that the `BLEND` and `CHAMFER` operations of a feature-history
//! section pick, by the names that the section stores for them.
//!
//! `siemens_nx.md` §7.1 "**Edge names.**" and "**Picked edges.**" state them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use super::feature_constructions::read_nullable_payload_ref;
use super::model_objects::{
    read_list_len, read_model_ref, read_om_scalar, read_state_object_id, ModelRef,
};
use super::operation_chain::ObjectStarts;
use super::operation_record::OperationPayload;
use super::reference_index::PayloadIndexToken;
use super::scalar::ShiftedBinary64;

/// The class number of an edge in a name record.
const EDGE_CLASS: [u8; 2] = [0x93, 0x8a];
/// In place of the body, node and class of an edge that no longer exists.
const NO_EDGE: [u8; 3] = [0x01; 3];
/// The largest number of an edge among the edges of the same two faces.
const NUMBER_MAX: u8 = 0x3f;
/// Follows the class byte of a `CHAMFER` payload.
const CHAMFER_HEADER: [u8; 4] = [0x00, 0x00, 0x01, 0x00];

/// A face, by the operation that made it and its label in that operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FaceName {
    /// The position of the operation in the list that the caller gives.
    pub(crate) operation: usize,
    pub(crate) label: u32,
}

/// An edge, by the two faces beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EdgeName {
    pub(crate) faces: [FaceName; 2],
    /// The number of the edge among the edges of the same two faces, from 1.
    pub(crate) number: u8,
}

/// The edges that each of `operations` picks. An operation is given by the
/// offset of its header in `section` and by its payload. `None` for another
/// operation than `BLEND` and `CHAMFER`, and where a pick does not read.
pub(crate) fn picked_edges(
    section: &[u8],
    operations: &[(usize, OperationPayload<'_>)],
) -> Vec<Option<Vec<EdgeName>>> {
    let picks = |payload: &OperationPayload<'_>| matches!(payload.name(), "BLEND" | "CHAMFER");
    let objects = operations
        .iter()
        .any(|(_, payload)| picks(payload))
        .then(|| ObjectStarts::read(section))
        .flatten();
    let Some(objects) = objects else {
        return vec![None; operations.len()];
    };
    let holders = operations
        .iter()
        .map(|(header, _)| objects.containing(*header))
        .collect::<Vec<_>>();
    let places = holders
        .iter()
        .enumerate()
        .filter_map(|(place, holder)| Some(((*holder)?, place)))
        .collect::<BTreeMap<_, _>>();
    operations
        .iter()
        .zip(&holders)
        .map(|((_, payload), holder)| {
            let records = match payload.name() {
                "BLEND" => blend_records(payload.payload(), (*holder)?),
                "CHAMFER" => chamfer_records(payload.payload(), (*holder)?),
                _ => None,
            }?;
            records
                .into_iter()
                .map(|record| edge_name(objects.object(record)?, record, &places))
                .collect()
        })
        .collect()
}

fn literal(bytes: &[u8], at: &mut usize, expected: &[u8]) -> Option<()> {
    bytes.get(*at..)?.starts_with(expected).then_some(())?;
    *at = at.checked_add(expected.len())?;
    Some(())
}

fn flag(bytes: &[u8], at: &mut usize) -> Option<()> {
    literal(bytes, at, &[0x00]).or_else(|| literal(bytes, at, &[0x01]))
}

fn tolerance(bytes: &[u8], at: &mut usize) -> Option<()> {
    let end = at.checked_add(8_usize)?;
    ShiftedBinary64::read(bytes.get(*at..end)?)?;
    *at = end;
    Some(())
}

fn record(bytes: &[u8], at: &mut usize, holder: usize) -> Option<usize> {
    match read_model_ref(bytes, at, holder)? {
        ModelRef::Index(record) => Some(record),
        ModelRef::Null => None,
    }
}

/// The one value that `read` gives for the start offsets of `bytes`.
pub(super) fn only<T>(bytes: &[u8], read: impl Fn(usize) -> Option<T>) -> Option<T> {
    super::unique_candidate((0..bytes.len()).filter_map(read))
}

/// The name records that a `BLEND` payload in the object `holder` lists.
fn blend_records(payload: &[u8], holder: usize) -> Option<Vec<usize>> {
    only(payload, |start| {
        let at = &mut { start };
        literal(payload, at, &[0x01, 0x00, 0x00, 0x00])?;
        flag(payload, at)?;
        literal(payload, at, &[0x00])?;
        tolerance(payload, at)?;
        literal(payload, at, &[0xff, 0x01])?;
        let len = read_list_len(payload, at)?;
        let class = *payload.get(*at)?;
        let records = (0..len)
            .map(|_| {
                literal(payload, at, &[class, 0xff, 0xff, 0xff])?;
                literal(payload, at, &[0x01, 0x01, 0x01, 0x00])?;
                tolerance(payload, at)?;
                let record = record(payload, at, holder)?;
                literal(payload, at, &[0x00, 0xff, 0xff, 0xff, 0xff, 0x00])?;
                flag(payload, at)?;
                Some(record)
            })
            .collect::<Option<Vec<_>>>()?;
        literal(payload, at, &[0x00, 0x00, 0x01, 0x02])?;
        Some(records)
    })
}

/// The name records that a `CHAMFER` payload in the object `holder` lists.
fn chamfer_records(payload: &[u8], holder: usize) -> Option<Vec<usize>> {
    let at = &mut 1;
    literal(payload, at, &CHAMFER_HEADER)?;
    tolerance(payload, at)?;
    if literal(payload, at, &[0x01, 0x02]).is_some() {
        return chamfer_chains(payload, at, holder);
    }
    for _ in 0..15 {
        read_om_scalar(payload, at)?;
    }
    super::read_fixed_array::<(), 3>(payload, at, |bytes, offset| {
        let token = PayloadIndexToken::read(bytes.get(offset..)?)?;
        Some(((), token.raw().len()))
    })?;
    literal(payload, at, &[0xff, 0x01])?;
    let len = read_list_len(payload, at)?;
    let records = (0..len)
        .map(|_| record(payload, at, holder))
        .collect::<Option<Vec<_>>>()?;
    literal(payload, at, &[0x00])?;
    let same_len = read_list_len(payload, at)? == len;
    literal(payload, at, &[0x01])?;
    same_len.then_some(records)
}

/// The name records of the chains of a `CHAMFER` payload, from its collector.
fn chamfer_chains(payload: &[u8], at: &mut usize, holder: usize) -> Option<Vec<usize>> {
    *at = at.checked_add(PayloadIndexToken::read(payload.get(*at..)?)?.raw().len())?;
    literal(payload, at, &[0x01, 0x02])?;
    *at = at.checked_add(1_usize)?;
    for _ in 0..3 {
        read_nullable_payload_ref(payload, at)?;
    }
    literal(payload, at, &[0x01])?;
    let chains = read_list_len(payload, at)?;
    let class = *payload.get(*at)?;
    let mut records = Vec::new();
    for _ in 0..chains {
        literal(payload, at, &[class, 0x01])?;
        let len = read_list_len(payload, at)?;
        for _ in 0..len {
            records.push(record(payload, at, holder)?);
        }
        literal(payload, at, &[0x01])?;
        (read_list_len(payload, at)? == len).then_some(())?;
        for _ in 0..=len {
            flag(payload, at)?;
        }
        literal(payload, at, &[0x00])?;
    }
    Some(records)
}

/// The name at the end of the name record `object`, whose number is `index`.
/// `places` gives the operation of each object that holds one.
fn edge_name(object: &[u8], index: usize, places: &BTreeMap<usize, usize>) -> Option<EdgeName> {
    only(object, |start| {
        let number = *object.get(start)?;
        (1..=NUMBER_MAX).contains(&number).then_some(())?;
        let at = &mut start.checked_add(1_usize)?;
        let first = *places.get(&record(object, at, index)?)?;
        let second = *places.get(&record(object, at, index)?)?;
        let faces = [
            FaceName {
                operation: first,
                label: read_state_object_id(object, at)?,
            },
            FaceName {
                operation: second,
                label: read_state_object_id(object, at)?,
            },
        ];
        read_nullable_payload_ref(object, at)?;
        if literal(object, at, &NO_EDGE).is_none() {
            read_model_ref(object, at, index)?;
            read_state_object_id(object, at)?;
            literal(object, at, &EDGE_CLASS)?;
        }
        (*at == object.len()).then_some(EdgeName { faces, number })
    })
}

#[cfg(test)]
mod tests;
