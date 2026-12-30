// SPDX-License-Identifier: Apache-2.0
//! Counted extrusion profile tokens with a shared duplicate-list witness.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::branch_items::BranchItems;
use super::operation_record::OperationPayload;
use super::reference_index::PayloadIndexToken;
use super::unique_candidate;
use cadmpeg_core::decode::u64_from_index;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtrudeProfileReferenceField {
    field_tag: u8,
    references: BranchItems<PayloadIndexToken>,
    primary_offset: u64,
    witness_offset: Option<u64>,
}

impl ExtrudeProfileReferenceField {
    pub(crate) fn field_tag(&self) -> u8 {
        self.field_tag
    }

    pub(crate) fn relocate(mut self, base: u64) -> Option<Self> {
        let width: u64 = self
            .references
            .as_slice()
            .iter()
            .map(|token| cadmpeg_core::decode::u64_from_index(token.raw().len()))
            .sum();
        self.primary_offset = base.checked_add(self.primary_offset)?;
        self.primary_offset.checked_add(width)?.checked_add(3_u64)?;
        if let Some(offset) = self.witness_offset {
            let offset = base.checked_add(offset)?;
            offset.checked_add(width)?.checked_add(2_u64)?;
            self.witness_offset = Some(offset);
        }
        Some(self)
    }

    pub(crate) fn references(
        &self,
    ) -> impl Iterator<Item = (PayloadIndexToken, u64, Option<u64>)> + '_ {
        self.references
            .as_slice()
            .iter()
            .scan(0_u64, move |relative, token| {
                let position = *relative;
                *relative = relative
                    .checked_add(cadmpeg_core::decode::u64_from_index(token.raw().len()))?;
                let primary = self.primary_offset.checked_add(position)?;
                let witness = match self.witness_offset {
                    Some(offset) => Some(offset.checked_add(position)?),
                    None => None,
                };
                Some((*token, primary, witness))
            })
    }
}

pub(crate) fn extrude_profile_references(
    record: OperationPayload<'_>,
) -> Option<ExtrudeProfileReferenceField> {
    if record.name() != "EXTRUDE" {
        return None;
    }
    let shape = unique_candidate(
        record
            .payload()
            .len()
            .checked_sub(6)
            .into_iter()
            .flat_map(|last| 0..last)
            .filter_map(|start| {
                if start
                    .checked_add(2_usize)
                    .and_then(|end| record.payload().get(start..end))
                    != Some(&[0x01, 0x02])
                    || start
                        .checked_add(3_usize)
                        .and_then(|idx| record.payload().get(idx))
                        != Some(&0x01)
                {
                    return None;
                }
                extrude_profile_reference_shape(record, start)
            }),
    );
    let (start, count, references_start, witness_start) = shape?;
    let count = usize::from(count.checked_sub(1_u8)?);

    let mut references = Vec::new();
    let mut at = references_start;
    for _ in 0..count {
        let token = record
            .payload()
            .get(at..)
            .and_then(PayloadIndexToken::read)?;
        at = at.checked_add(token.raw().len())?;
        references.push(token);
    }
    let primary_offset = record.payload_offset().checked_add(references_start)?;
    let witness_offset = witness_start.and_then(|start| {
        record
            .payload_offset()
            .checked_add(start)?
            .checked_add(2_usize)
    });
    let field_tag = *record.payload().get(start.checked_add(2_usize)?)?;
    BranchItems::new(references)
        .ok()
        .map(|references| ExtrudeProfileReferenceField {
            field_tag,
            references,
            primary_offset: u64_from_index(primary_offset),
            witness_offset: witness_offset.map(u64_from_index),
        })
}

fn extrude_profile_reference_shape(
    record: OperationPayload<'_>,
    start: usize,
) -> Option<(usize, u8, usize, Option<usize>)> {
    let count = *record.payload().get(start.checked_add(4_usize)?)?;
    if count < 2 {
        return None;
    }
    let references_start = start.checked_add(5_usize)?;
    let mut at = references_start;
    for _ in 1..count {
        let token = PayloadIndexToken::read(record.payload().get(at..)?)?;
        at = at.checked_add(token.raw().len())?;
    }
    if record.payload().get(at..at.checked_add(3_usize)?) != Some(&[0x01, 0x03, 0x79]) {
        return None;
    }
    record.payload_offset().checked_add(references_start)?;
    let encoded_references = record.payload().get(references_start..at)?;
    let payload = record.payload();
    let witness_start = unique_candidate(
        super::scan::prefix_matches(payload, encoded_references).filter_map(|mid| {
            let witness_start = mid.checked_sub(2)?;
            let tail = mid.checked_add(encoded_references.len())?;
            let tail_end = tail.checked_add(2_usize)?;
            record.payload_offset().checked_add(tail_end)?;
            (payload.get(witness_start..mid) == Some(&[0x01, count])
                && payload.get(tail..tail_end) == Some(&[0x00, 0x00]))
            .then_some(witness_start)
        }),
    );
    Some((start, count, references_start, witness_start))
}
