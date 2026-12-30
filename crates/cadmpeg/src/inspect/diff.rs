// SPDX-License-Identifier: Apache-2.0
//! Positional byte diff between two files.
//!
//! The comparison is positional, not an edit script: byte `n` of the first file
//! is compared with byte `n` of the second. Probe variants of one exporter keep
//! their field offsets, so a positional diff points straight at the changed
//! fields. An inserted byte shifts everything after it and shows up as one long
//! run, which is itself the signal that the files are not positional variants.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::num::NonZeroU64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DiffRun {
    start: u64,
    len: NonZeroU64,
}

impl DiffRun {
    const fn single(start: u64) -> Self {
        Self {
            start,
            len: NonZeroU64::MIN,
        }
    }

    pub(super) const fn start(self) -> u64 {
        self.start
    }

    pub(super) const fn len(self) -> NonZeroU64 {
        self.len
    }

    pub(super) fn end(self) -> u64 {
        let end = self.start.checked_add(self.len.get());
        assert!(end.is_some(), "diff run end offset overflow");
        let Some(end) = end else {
            return self.start;
        };
        end
    }

    fn extend_to(&mut self, offset: u64) {
        let Some(covered) = offset
            .checked_sub(self.start)
            .and_then(|distance| distance.checked_add(1))
            .and_then(NonZeroU64::new)
        else {
            return;
        };
        self.len = self.len.max(covered);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::inspect) struct DiffSummary {
    len_a: u64,
    len_b: u64,
    differing: u64,
    pub(super) run_count: usize,
    runs: Vec<DiffRun>,
}

impl DiffSummary {
    pub(super) fn first(&self) -> Option<u64> {
        self.runs.first().map(|run| run.start)
    }

    pub(super) const fn len_a(&self) -> u64 {
        self.len_a
    }

    pub(super) const fn len_b(&self) -> u64 {
        self.len_b
    }

    pub(super) fn compared(&self) -> u64 {
        self.len_a.min(self.len_b)
    }

    pub(super) const fn differing(&self) -> u64 {
        self.differing
    }

    pub(super) fn runs(&self) -> &[DiffRun] {
        &self.runs
    }

    pub(super) const fn identical(&self) -> bool {
        self.len_a == self.len_b && self.differing == 0
    }
}

pub(super) fn compare(a: &[u8], b: &[u8], gap: u64, limit: super::CountLimit) -> DiffSummary {
    let compared = a.len().min(b.len());
    let mut runs: Vec<DiffRun> = Vec::new();
    let mut run_count = 0_usize;
    let mut last_end = 0_u64;
    let mut differing = 0_u64;
    for offset in 0..compared {
        if a[offset] == b[offset] {
            continue;
        }
        if let Some(next_diff) = differing.checked_add(1_u64) {
            differing = next_diff;
        }
        let offset = cadmpeg_core::decode::u64_from_index(offset);
        if run_count == 0
            || offset
                .checked_sub(last_end)
                .is_some_and(|distance| distance > gap)
        {
            if let Some(next_run) = run_count.checked_add(1_usize) {
                run_count = next_run;
            }
            if limit.is_none_or(|max| runs.len() < max.get()) {
                runs.push(DiffRun::single(offset));
            }
        } else if runs.len() == run_count {
            if let Some(last) = runs.last_mut() {
                last.extend_to(offset);
            }
        }
        if let Some(next_end) = offset.checked_add(1_u64) {
            last_end = next_end;
        }
    }
    DiffSummary {
        len_a: cadmpeg_core::decode::u64_from_index(a.len()),
        len_b: cadmpeg_core::decode::u64_from_index(b.len()),
        differing,
        run_count,
        runs,
    }
}

#[cfg(test)]
mod tests {
    use super::{compare, DiffRun};

    fn run(start: u64, len: u64) -> DiffRun {
        let mut run = DiffRun::single(start);
        run.extend_to(start + len - 1);
        run
    }

    #[test]
    fn unrepresentable_diff_span_does_not_extend_a_run() {
        let mut run = DiffRun::single(0);
        run.extend_to(u64::MAX);
        assert_eq!(run.len().get(), 1);
    }

    #[test]
    fn limited_runs_still_count_coalesced_differences_after_the_prefix() {
        let summary = compare(
            b"abcdefghij",
            b"XXcdXfXhiX",
            1,
            std::num::NonZeroUsize::new(1),
        );
        assert_eq!(summary.runs(), &[run(0, 2)]);
        assert_eq!(summary.run_count, 3);
        assert_eq!(summary.differing(), 5);
    }
}
