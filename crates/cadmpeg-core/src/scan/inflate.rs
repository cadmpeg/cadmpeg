// SPDX-License-Identifier: Apache-2.0
//! Bounded inflate steps with admission before output production.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{ScanBudget, StopReason};
use crate::decode::scan_budget::RetainedLease;
use crate::decode::{u64_from_index, View};
use flate2::{Decompress, FlushDecompress, Status};

const CHUNK: usize = 4096;
const INFLATE_STATE_BYTES: u64 = 128 * 1024;

/// Compression framing of a feature-list member.
#[derive(Debug, Clone, Copy)]
pub enum InflateFraming {
    /// Raw DEFLATE, as used by ZIP members.
    Raw,
    /// Zlib header and checksum.
    Zlib,
    /// Zstandard frames, including skippable frames.
    Zstd,
}

impl ScanBudget<'_> {
    /// Inflates an acquired member in bounded steps and returns consumed input.
    pub fn inflate(
        &self,
        source: View<'_>,
        framing: InflateFraming,
    ) -> Result<(Vec<u8>, usize), StopReason> {
        if matches!(framing, InflateFraming::Zstd) {
            let bytes = crate::decode::zstd::scan::decode(source, self)?;
            return Ok((bytes, source.window().len()));
        }
        let _state = self.retain_lease(INFLATE_STATE_BYTES)?;
        let mut decoder = Decompress::new(matches!(framing, InflateFraming::Zlib));
        let mut input = source;
        let mut output = Vec::new();
        let mut output_lease = RetainedLease::empty(self);
        loop {
            self.check()?;
            let capacity = usize::try_from(self.expansion_available().min(u64_from_index(CHUNK)))
                .map_err(|_| StopReason::ExpandedBytes)?;
            let reserved = u64_from_index(capacity);
            self.expand(reserved)?;
            let mut step = self.retain_lease(reserved)?;
            let mut chunk = [0; CHUNK];
            let before_in = decoder.total_in();
            let before_out = decoder.total_out();
            let available = input.remaining().min(CHUNK);
            let bytes = input
                .unread()
                .get(..available)
                .ok_or_else(|| StopReason::Truncated("compressed member".into()))?;
            let status = decoder
                .decompress(bytes, &mut chunk[..capacity], FlushDecompress::None)
                .map_err(|error| StopReason::Malformed(error.to_string()))?;
            let consumed = decoder
                .total_in()
                .checked_sub(before_in)
                .ok_or_else(|| StopReason::Malformed("DEFLATE input counter went backwards".into()))
                .and_then(|delta| usize::try_from(delta).map_err(|_| StopReason::SourceBytes))?;
            let produced = decoder
                .total_out()
                .checked_sub(before_out)
                .ok_or_else(|| {
                    StopReason::Malformed("DEFLATE output counter went backwards".into())
                })
                .and_then(|delta| usize::try_from(delta).map_err(|_| StopReason::ExpandedBytes))?;
            let unused = capacity
                .checked_sub(produced)
                .ok_or(StopReason::ExpandedBytes)?;
            self.release_expansion(u64_from_index(unused));
            input.req_take(consumed)?;
            output
                .try_reserve(produced)
                .or_else(|_| output.try_reserve_exact(produced))
                .map_err(|_| StopReason::RetainedBytes)?;
            output.extend_from_slice(&chunk[..produced]);
            let total_in = if status == Status::StreamEnd {
                Some(usize::try_from(decoder.total_in()).map_err(|_| StopReason::SourceBytes)?)
            } else {
                None
            };
            let kept = u64_from_index(produced);
            step.keep(kept);
            output_lease.adopt(kept)?;
            drop(step);
            if let Some(total_in) = total_in {
                output_lease.keep_all();
                return Ok((output, total_in));
            }
            if capacity == 0 {
                return Err(self.refuse(StopReason::ExpandedBytes));
            }
            if consumed == 0 && produced == 0 {
                return Err(StopReason::Truncated("compressed member".into()));
            }
        }
    }
}
