// SPDX-License-Identifier: Apache-2.0
//! Scan-budget admission around the shared Zstandard block reader.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    frame_header, skip_body, ActiveFrame, FrameFacts, FrameFault, BLOCK_BYTES, MAX_DECODER_WINDOW,
};
use crate::decode::scan_budget::{RetainedLease, ScanBudget, StopReason};
use crate::decode::{u64_from_index, View};
use crate::CodecError;

const LITERAL_BYTES: u64 = 1024 * 1024;
const DECODER_STORAGE: u64 = 4 * 1024 * 1024;
const CHUNK: usize = 4096;

fn failure(error: &CodecError) -> StopReason {
    StopReason::Malformed(error.to_string())
}

impl From<FrameFault> for StopReason {
    fn from(fault: FrameFault) -> Self {
        match fault {
            FrameFault::Truncated => Self::Truncated("Zstandard frame".into()),
            FrameFault::ReservedBlock => Self::Malformed("Zstandard reserved block type".into()),
            FrameFault::BlockTooLarge => Self::Malformed("Zstandard block maximum".into()),
        }
    }
}

fn admit_window(facts: &FrameFacts, budget: &ScanBudget<'_>) -> Result<(), StopReason> {
    if facts.window > MAX_DECODER_WINDOW {
        return Err(StopReason::Unsupported("Zstandard window".into()));
    }
    if facts
        .content_size
        .is_some_and(|size| size > budget.expansion_available())
    {
        return Err(budget.refuse(StopReason::ExpandedBytes));
    }
    Ok(())
}

pub(crate) fn decode(source: View<'_>, budget: &ScanBudget<'_>) -> Result<Vec<u8>, StopReason> {
    let mut input = source
        .child(source.start(), source.end())
        .ok_or_else(|| StopReason::Truncated("Zstandard input".into()))?;
    if input.is_empty() {
        return Err(StopReason::Truncated("Zstandard frame".into()));
    }
    let mut output = Vec::new();
    let mut output_lease = RetainedLease::empty(budget);
    while !input.is_empty() {
        budget.check()?;
        let start = input.position();
        let whole = input
            .child(start, input.end())
            .ok_or_else(|| StopReason::Truncated("Zstandard frame".into()))?;
        let (body, facts) = frame_header(whole).map_err(|error| failure(&error))?;
        if let Some(facts) = facts {
            admit_window(&facts, budget)?;
        }
        let end = skip_body(body, facts.as_ref(), || budget.check())?;
        let frame_len = end
            .position()
            .checked_sub(start)
            .ok_or_else(|| StopReason::Malformed("Zstandard frame length underflow".into()))?;
        let frame = input.req_take_child(frame_len)?;
        let Some(facts) = facts else {
            continue;
        };
        let storage = facts
            .window
            .checked_mul(4)
            .and_then(|bytes| bytes.checked_add(DECODER_STORAGE))
            .ok_or(StopReason::RetainedBytes)?;
        let _storage = budget.retain_lease(storage)?;
        let mut active =
            ActiveFrame::open(frame.window(), facts).map_err(|error| failure(&error))?;
        let mut reserved = 0_u64;
        while !active.decoder.is_finished() {
            budget.check()?;
            let header = active.peek_block()?;
            let allowance = if header.kind == 2 {
                LITERAL_BYTES
                    .checked_add(BLOCK_BYTES)
                    .ok_or(StopReason::ExpandedBytes)?
            } else {
                header.declared
            };
            budget.expand(allowance)?;
            reserved = reserved
                .checked_add(allowance)
                .ok_or(StopReason::ExpandedBytes)?;
            active
                .decode_block(header)
                .map_err(|error| failure(&error))?;
            while active.decoder.can_collect() != 0 {
                budget.check()?;
                let capacity = active.decoder.can_collect().min(CHUNK);
                if active
                    .produced
                    .checked_add(u64_from_index(capacity))
                    .is_none()
                {
                    return Err(StopReason::ExpandedBytes);
                }
                let mut chunk_lease = budget.retain_lease(u64_from_index(capacity))?;
                output
                    .try_reserve(capacity)
                    .or_else(|_| output.try_reserve_exact(capacity))
                    .map_err(|_| StopReason::RetainedBytes)?;
                let mut chunk = [0; CHUNK];
                let count = active
                    .read_output(&mut chunk[..capacity])
                    .map_err(|error| failure(&error))?;
                if count == 0 {
                    return Err(StopReason::Malformed("Zstandard output progress".into()));
                }
                output.extend_from_slice(&chunk[..count]);
                let kept = u64_from_index(count);
                chunk_lease.keep(kept);
                output_lease.adopt(kept)?;
            }
            let decoded_bound = active
                .produced
                .checked_add(active.window)
                .ok_or(StopReason::ExpandedBytes)?;
            if reserved > decoded_bound {
                budget.release_expansion(reserved.abs_diff(decoded_bound));
                reserved = decoded_bound;
            }
        }
        let produced = active.produced;
        active.close().map_err(|error| failure(&error))?;
        budget.release_expansion(
            reserved
                .checked_sub(produced)
                .ok_or(StopReason::ExpandedBytes)?,
        );
    }
    output_lease.keep_all();
    Ok(output)
}
