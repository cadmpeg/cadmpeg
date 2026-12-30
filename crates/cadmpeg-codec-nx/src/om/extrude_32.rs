// SPDX-License-Identifier: Apache-2.0
//! Structured extrusion branch with three byte-counted reference lanes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::branch_items::BranchItems;
use super::compact::{CompactIndexAtom, WrappedCompactIndex};
use super::operation_record::OperationBodyInput;
use super::reference_index::FeatureReferenceToken;
use super::scalar::ShiftedBinary64;
use cadmpeg_core::decode::View;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Extrude32Frame<B> {
    origin: u64,
    first_offset: u64,
    second_offset: u64,
    terminal_offset: u64,
    scalar: ShiftedBinary64,
    atoms: BranchItems<(WrappedCompactIndex, B)>,
    first: BranchItems<(CompactIndexAtom, B)>,
    second: BranchItems<(CompactIndexAtom, B)>,
    terminal: FeatureReferenceToken,
}

impl<B> Extrude32Frame<B> {
    pub(crate) fn new(
        origin: u64,
        scalar: ShiftedBinary64,
        atoms: BranchItems<(WrappedCompactIndex, B)>,
        first: BranchItems<(CompactIndexAtom, B)>,
        second: BranchItems<(CompactIndexAtom, B)>,
        terminal: FeatureReferenceToken,
    ) -> Result<Self, &'static str> {
        let atoms_len = 4_u64
            .checked_mul(cadmpeg_core::decode::u64_from_index(atoms.len()))
            .ok_or("source_offset: extrusion branch end overflows")?;
        let first_offset = origin
            .checked_add(15_u64)
            .and_then(|at| at.checked_add(atoms_len))
            .ok_or("source_offset: extrusion branch end overflows")?;
        let second_offset = first_offset
            .checked_add(super::branch_items::byte_len_sum(
                first.as_slice(),
                |(t, _)| t.raw().len(),
            ))
            .and_then(|at| at.checked_add(2_u64))
            .ok_or("source_offset: extrusion branch end overflows")?;
        let terminal_offset = second_offset
            .checked_add(super::branch_items::byte_len_sum(
                second.as_slice(),
                |(t, _)| t.raw().len(),
            ))
            .and_then(|at| at.checked_add(2_u64))
            .ok_or("source_offset: extrusion branch end overflows")?;
        terminal_offset
            .checked_add(cadmpeg_core::decode::u64_from_index(terminal.raw().len()))
            .and_then(|at| at.checked_add(2_u64))
            .ok_or("source_offset: extrusion branch end overflows")?;
        Ok(Self {
            origin,
            first_offset,
            second_offset,
            terminal_offset,
            scalar,
            atoms,
            first,
            second,
            terminal,
        })
    }
    pub(crate) fn origin(&self) -> u64 {
        self.origin
    }
    pub(crate) fn scalar(&self) -> ShiftedBinary64 {
        self.scalar
    }
    pub(crate) fn terminal(&self) -> FeatureReferenceToken {
        self.terminal
    }
    pub(crate) fn terminal_offset(&self) -> u64 {
        self.terminal_offset
    }
    pub(crate) fn atom_members(&self) -> &BranchItems<(WrappedCompactIndex, B)> {
        &self.atoms
    }
    pub(crate) fn first_members(&self) -> &BranchItems<(CompactIndexAtom, B)> {
        &self.first
    }
    pub(crate) fn second_members(&self) -> &BranchItems<(CompactIndexAtom, B)> {
        &self.second
    }

    pub(crate) fn atoms(&self) -> impl Iterator<Item = (WrappedCompactIndex, &B, u64)> + Clone {
        let base = self.origin.checked_add(13_u64);
        self.atoms
            .as_slice()
            .iter()
            .enumerate()
            .scan(base, |base, (slot, (token, binding))| {
                let start = (*base)?;
                let delta = 4_u64.checked_mul(cadmpeg_core::decode::u64_from_index(slot))?;
                Some((*token, binding, start.checked_add(delta)?))
            })
    }
    pub(crate) fn first_indices(
        &self,
    ) -> impl Iterator<Item = (CompactIndexAtom, &B, u64)> + Clone {
        compact_positions(&self.first, self.first_offset)
    }
    pub(crate) fn second_indices(
        &self,
    ) -> impl Iterator<Item = (CompactIndexAtom, &B, u64)> + Clone {
        compact_positions(&self.second, self.second_offset)
    }
    pub(crate) fn relocate(self, base: u64) -> Option<Self> {
        Self::new(
            base.checked_add(self.origin)?,
            self.scalar,
            self.atoms,
            self.first,
            self.second,
            self.terminal,
        )
        .ok()
    }
    pub(crate) fn map_bindings<C>(self, mut map: impl FnMut(u32, B) -> C) -> Extrude32Frame<C> {
        Extrude32Frame {
            origin: self.origin,
            first_offset: self.first_offset,
            second_offset: self.second_offset,
            terminal_offset: self.terminal_offset,
            scalar: self.scalar,
            atoms: self
                .atoms
                .map_indexed(|_, (token, binding)| (token, map(token.value(), binding))),
            first: self
                .first
                .map_indexed(|_, (token, binding)| (token, map(token.value(), binding))),
            second: self
                .second
                .map_indexed(|_, (token, binding)| (token, map(token.value(), binding))),
            terminal: self.terminal,
        }
    }
}

fn compact_positions<B>(
    members: &BranchItems<(CompactIndexAtom, B)>,
    at: u64,
) -> impl Iterator<Item = (CompactIndexAtom, &B, u64)> + Clone {
    members
        .as_slice()
        .iter()
        .scan(at, |cursor, (token, binding)| {
            let offset = *cursor;
            *cursor =
                cursor.checked_add(cadmpeg_core::decode::u64_from_index(token.raw().len()))?;
            Some((*token, binding, offset))
        })
}

pub(crate) fn extrude_payload_32_branch(
    record: OperationBodyInput<'_>,
) -> Option<Extrude32Frame<()>> {
    if record.name() != "EXTRUDE" {
        return None;
    }
    let reference = super::operation_body_reference(record)?;
    let end = reference
        .offset
        .checked_sub(record.offset())?
        .checked_add(reference.object_index.raw().len())?;
    let scalar_start = end.checked_add(4_usize)?;
    if record.bytes().get(end..scalar_start) != Some(&[0xff, 0x32, 0x00, 0x00]) {
        return None;
    }
    let mut at = end.checked_add(12_usize)?;
    let scalar = record
        .bytes()
        .get(scalar_start..at)
        .and_then(ShiftedBinary64::read)?;
    let atoms = counted_lane(record.bytes(), &mut at, |bytes| {
        Some((WrappedCompactIndex::read(View::u32_be_at(bytes, 0)?)?, 4))
    })?;
    let mut compact = |bytes: &[u8]| {
        let token = CompactIndexAtom::read(bytes)?;
        Some((token, token.raw().len()))
    };
    let first = counted_lane(record.bytes(), &mut at, &mut compact)?;
    let second = counted_lane(record.bytes(), &mut at, compact)?;
    let term_start = at.checked_add(2_usize)?;
    if record.bytes().get(at..term_start) != Some(&[0x00, 0x01]) {
        return None;
    }
    let terminal = record
        .bytes()
        .get(term_start..)
        .and_then(FeatureReferenceToken::read)?;
    let next = term_start.checked_add(terminal.raw().len())?;
    if terminal.value() != reference.object_index.value()
        || record.bytes().get(next..next.checked_add(2_usize)?) != Some(&[0x00, 0x00])
    {
        return None;
    }
    let origin = record.offset().checked_add(end)?.checked_add(1_usize)?;
    Extrude32Frame::new(
        cadmpeg_core::decode::u64_from_index(origin),
        scalar,
        atoms,
        first,
        second,
        terminal,
    )
    .ok()
}

fn counted_lane<T>(
    bytes: &[u8],
    at: &mut usize,
    mut read: impl FnMut(&[u8]) -> Option<(T, usize)>,
) -> Option<BranchItems<(T, ())>> {
    if bytes.get(*at) != Some(&0x01) {
        return None;
    }
    let &count = bytes.get(at.checked_add(1_usize)?)?;
    if count < 2 {
        return None;
    }
    *at = at.checked_add(2_usize)?;
    let mut values = Vec::new();
    for _ in 1..count {
        let (token, width) = bytes.get(*at..).and_then(&mut read)?;
        *at = at.checked_add(width)?;
        values.push((token, ()));
    }
    BranchItems::new(values).ok()
}
