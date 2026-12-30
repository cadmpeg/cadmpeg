// SPDX-License-Identifier: Apache-2.0
//! Counted `THRU_CURVE` frames with positions derived from token widths.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::branch_items::{read_branch_frame, BranchItems};
use super::operation_record::OperationPayload;
use super::reference_index::{token_offsets, PayloadIndexToken};
use super::surface_envelope::thru_curve_payload_references;
use super::thru_curve_endings::{ThruCurveBranchSuffix, ThruCurveGroupTerminator};
use super::thru_curve_state::ThruCurveBranchItems;
use cadmpeg_core::decode::u64_from_index;
use std::num::NonZeroU8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThruCurveBranch<B> {
    pub(crate) mode: NonZeroU8,
    pub(crate) members: ThruCurveBranchItems<(PayloadIndexToken, B)>,
    pub(crate) terminal: (PayloadIndexToken, B),
    pub(crate) suffix: ThruCurveBranchSuffix,
}

impl<B> ThruCurveBranch<B> {
    pub(crate) fn member_positions(&self) -> impl Iterator<Item = u64> + '_ {
        token_offsets(self.members.as_slice(), 3, |(token, _)| token.raw().len())
    }

    pub(crate) fn terminal_position(&self) -> u64 {
        8_u64
            .checked_add(u64_from_index(self.members.state_lane_len()))
            .and_then(|fixed| {
                super::reference_index::checked_token_frame_end(
                    0,
                    fixed,
                    self.members.as_slice().iter().map(|(token, _)| Some(token)),
                    "source_offset: THRU_CURVE branch frame overflows",
                )
                .ok()
            })
            .unwrap_or(u64::MAX)
    }

    fn byte_len(&self) -> u64 {
        [
            self.terminal_position(),
            u64_from_index(self.terminal.0.raw().len()),
            3_u64,
        ]
        .into_iter()
        .sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThruCurveGroup<B> {
    offset: u64,
    branches: BranchItems<ThruCurveBranch<B>>,
    terminator: ThruCurveGroupTerminator,
}

impl<B> ThruCurveGroup<B> {
    pub(crate) fn new(
        offset: u64,
        branches: BranchItems<ThruCurveBranch<B>>,
        terminator: ThruCurveGroupTerminator,
    ) -> Result<Self, &'static str> {
        let byte_len = branches
            .as_slice()
            .iter()
            .try_fold(1_u64, |acc, branch| acc.checked_add(branch.byte_len()))
            .and_then(|len| len.checked_add(u64_from_index(terminator.bytes().len())))
            .ok_or("source_offset: THRU_CURVE group frame overflows")?;
        offset
            .checked_add(byte_len)
            .ok_or("source_offset: THRU_CURVE group frame overflows")?;
        Ok(Self {
            offset,
            branches,
            terminator,
        })
    }

    pub(crate) fn offset(&self) -> u64 {
        self.offset
    }
    pub(crate) fn branches(&self) -> &BranchItems<ThruCurveBranch<B>> {
        &self.branches
    }
    pub(crate) fn terminator(&self) -> ThruCurveGroupTerminator {
        self.terminator
    }
    pub(crate) fn branch_offsets(&self) -> impl Iterator<Item = u64> + '_ {
        let mut next = self.offset.checked_add(1);
        self.branches.as_slice().iter().map_while(move |branch| {
            let offset = next?;
            next = offset.checked_add(branch.byte_len());
            Some(offset)
        })
    }
}

impl ThruCurveGroup<()> {
    pub(crate) fn resolve<B>(
        self,
        file_base: u64,
        mut target: impl FnMut(PayloadIndexToken) -> B,
    ) -> Option<ThruCurveGroup<B>> {
        let offset = self.offset.checked_add(file_base)?;
        let mut branches = Vec::new();
        for branch in self.branches.into_vec() {
            let members = branch
                .members
                .map_indexed(|_, (token, ())| (token, target(token)));
            let terminal = (branch.terminal.0, target(branch.terminal.0));
            branches.push(ThruCurveBranch {
                mode: branch.mode,
                members,
                terminal,
                suffix: branch.suffix,
            });
        }
        let branches = BranchItems::new(branches).ok()?;
        ThruCurveGroup::new(offset, branches, self.terminator).ok()
    }
}

fn thru_curve_payload_branch(
    record: OperationPayload<'_>,
    at: usize,
) -> Option<(ThruCurveBranch<()>, usize)> {
    let payload = record.payload();
    let frame = read_branch_frame(payload, at, |bytes, cursor, declared_count| {
        let (witnessed, lane, end) = super::branch_items::read_state_lane(bytes, cursor)?;
        if witnessed != Some(declared_count) {
            return None;
        }
        let (lane, end) = if lane.iter().all(|&byte| byte == 0) {
            (lane, end)
        } else {
            let start = cursor.checked_add(2)?;
            let stop = start.checked_add(18)?;
            (bytes.get(start..stop)?, stop)
        };
        Some((lane, end))
    })?;
    let mode = NonZeroU8::new(frame.mode)?;
    let members = frame.members.map_indexed(|_, token| (token, ())).into_vec();
    let members = ThruCurveBranchItems::from_parts(members, frame.lane).ok()?;
    let suffix_end = frame.end.checked_add(2)?;
    let suffix: [u8; 2] = payload.get(frame.end..suffix_end)?.try_into().ok()?;
    let suffix = ThruCurveBranchSuffix::try_from(suffix).ok()?;
    Some((
        ThruCurveBranch {
            mode,
            members,
            terminal: (frame.terminal, ()),
            suffix,
        },
        suffix_end,
    ))
}

pub(crate) fn thru_curve_payload_branch_group(
    record: OperationPayload<'_>,
) -> Option<ThruCurveGroup<()>> {
    let envelope = thru_curve_payload_references(record)?;
    let mut at = envelope.byte_len();
    let group_offset = at;
    let Some(declared_count @ 2..) = record.payload().get(at).copied() else {
        return None;
    };
    at = at.checked_add(1)?;
    let mut branches = Vec::new();
    for _ in 1..declared_count {
        let (branch, next) = thru_curve_payload_branch(record, at)?;
        branches.push(branch);
        at = next;
    }
    let terminator = ThruCurveGroupTerminator::ALL
        .into_iter()
        .find(|terminator| {
            at.checked_add(terminator.bytes().len())
                .and_then(|stop| record.payload().get(at..stop))
                == Some(terminator.bytes())
        })?;
    let offset = record.payload_offset().checked_add(group_offset)?;
    let Ok(branches) = BranchItems::new(branches) else {
        return None;
    };
    ThruCurveGroup::new(u64_from_index(offset), branches, terminator).ok()
}
