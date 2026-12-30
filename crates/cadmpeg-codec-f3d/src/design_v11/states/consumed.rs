// SPDX-License-Identifier: Apache-2.0
//! Compact per-history consumed-key timelines and content-ordered ranks.
//!
//! Each history's placed consumed keys are stored once sorted by consumer
//! position (`O(|placed|)` memory), representing every timeline position's
//! `{ key | consumer > pos }` as a compact suffix cutoff (`ConsumedCutoff`).
//! Unique suffixes are assigned a `ConsumedRank(u32)` strictly matching the
//! lexicographic `Ord` of `BTreeSet<u64>` (`ConsumedRank::EMPTY == 0`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;

use crate::history::stored_states::Want;

/// Compact suffix cutoff identifying a consumed-key set within one history's
/// [`ConsumedTimeline`].
///
/// Equality and hashing compare the timeline id and suffix start. This type
/// intentionally does **not** implement `Ord` so callers never order cutoffs by
/// allocation or timeline order instead of content order ([`ConsumedRank`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ConsumedCutoff {
    history_timeline_id: u32,
    suffix_start: u32,
}

impl ConsumedCutoff {
    pub(crate) const fn history_timeline_id(self) -> u32 {
        self.history_timeline_id
    }

    pub(crate) const fn suffix_start(self) -> u32 {
        self.suffix_start
    }
}

/// Lexicographic content rank over the unique consumed sets of one history
/// (`ConsumedRank::EMPTY == ConsumedRank(0)` is always the empty set).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ConsumedRank(u32);

impl ConsumedRank {
    pub(crate) const EMPTY: Self = Self(0);

    #[cfg(test)]
    pub(crate) const fn raw(self) -> u32 {
        self.0
    }
}

/// Compact want ordered identically to `stored_states::Want` (`state`, then
/// lexicographic `consumed` content order via [`ConsumedRank`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct RankedWant {
    pub(crate) state: i64,
    pub(crate) content_rank: ConsumedRank,
}

impl RankedWant {
    pub(crate) const fn empty(state: i64) -> Self {
        Self {
            state,
            content_rank: ConsumedRank::EMPTY,
        }
    }

    pub(crate) const fn new(state: i64, content_rank: ConsumedRank) -> Self {
        Self {
            state,
            content_rank,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ConsumedEvent {
    consumer: usize,
    key: u64,
}

/// Per-history compact timeline of placed consumed keys.
///
/// Stores only the `|placed|` keys that have a known consumer position, sorted
/// by `(consumer, key)`. Distinct consumer positions define strictly nested
/// suffixes `S_0 ⊃ S_1 ⊃ ... ⊃ S_{k-1} ⊃ S_k = ∅`, ranked in exact
/// lexicographic `BTreeSet<u64>` order in `O(|placed| log |placed|)` time and
/// `O(|placed|)` memory.
pub(crate) struct ConsumedTimeline {
    history_timeline_id: u32,
    events: Vec<ConsumedEvent>,
    /// Strictly increasing distinct consumer positions (`len == k`).
    group_consumers: Vec<usize>,
    /// Start index in `events` for each suffix group (`len == k + 1`, last is `events.len()`).
    #[cfg(test)]
    group_starts: Vec<u32>,
    /// Lexicographic content rank for each suffix group (`len == k + 1`, last is `EMPTY`).
    rank_of_group: Vec<ConsumedRank>,
    /// Suffix start index in `events` indexed by `ConsumedRank::0` (`len == k + 1`).
    suffix_start_of_rank: Vec<u32>,
}

impl ConsumedTimeline {
    /// Builds a compact consumed timeline from one history's `placed` map
    /// (`key -> Option<consumer_position>`).
    pub(crate) fn try_new(
        history_timeline_id: u32,
        placed: &BTreeMap<u64, Option<usize>>,
    ) -> Result<Self, CodecError> {
        let mut events = placed
            .iter()
            .filter_map(|(&key, &consumer)| {
                Some(ConsumedEvent {
                    consumer: consumer?,
                    key,
                })
            })
            .collect::<Vec<_>>();
        events.sort_unstable_by_key(|event| (event.consumer, event.key));

        let event_count = u32::try_from(events.len()).map_err(|_| {
            CodecError::malformed("F3D consumed body timeline exceeds supported event range")
        })?;

        let mut group_consumers = Vec::new();
        let mut group_starts = Vec::new();
        let mut batch_min = Vec::new();
        let mut batch_max = Vec::new();

        let mut idx = 0_usize;
        while idx < events.len() {
            let consumer = events[idx].consumer;
            let start = u32::try_from(idx).map_err(|_| {
                CodecError::malformed("F3D consumed body timeline exceeds supported event range")
            })?;
            let min_key = events[idx].key;
            let mut end = idx.checked_add(1).ok_or_else(|| {
                CodecError::malformed("F3D consumed body timeline index overflow")
            })?;
            while end < events.len() && events[end].consumer == consumer {
                end = end.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("F3D consumed body timeline index overflow")
                })?;
            }
            let max_idx = end.checked_sub(1).ok_or_else(|| {
                CodecError::malformed("F3D consumed body timeline index underflow")
            })?;
            let max_key = events[max_idx].key;
            group_consumers.push(consumer);
            group_starts.push(start);
            batch_min.push(min_key);
            batch_max.push(max_key);
            idx = end;
        }
        group_starts.push(event_count);

        let k = group_consumers.len();
        let mut rank_of_group: Vec<ConsumedRank> = (0..=k).map(|_| ConsumedRank::EMPTY).collect();
        let mut suffix_start_of_rank: Vec<u32> = (0..=k).map(|_| event_count).collect();

        if k > 0 {
            let last_group = k.checked_sub(1).ok_or_else(|| {
                CodecError::malformed("F3D consumed body timeline group count underflow")
            })?;
            let mut suffix_max: Vec<u64> = (0..k).map(|_| 0_u64).collect();
            suffix_max[last_group] = batch_max[last_group];
            for g in (0..last_group).rev() {
                let next_g = g.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("F3D consumed body timeline group index overflow")
                })?;
                suffix_max[g] = suffix_max[next_g].max(batch_max[g]);
            }

            let order = lexicographic_suffix_order(&batch_min, &suffix_max)?;
            for (pos, group) in order.into_iter().enumerate() {
                let rank_index = pos.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("F3D consumed body timeline exceeds supported rank range")
                })?;
                let rank_raw = u32::try_from(rank_index).map_err(|_| {
                    CodecError::malformed("F3D consumed body timeline exceeds supported rank range")
                })?;
                let rank = ConsumedRank(rank_raw);
                rank_of_group[group] = rank;
                suffix_start_of_rank[rank_index] = group_starts[group];
            }
        }

        Ok(Self {
            history_timeline_id,
            events,
            group_consumers,
            #[cfg(test)]
            group_starts,
            rank_of_group,
            suffix_start_of_rank,
        })
    }

    #[cfg(test)]
    pub(crate) const fn history_timeline_id(&self) -> u32 {
        self.history_timeline_id
    }

    /// Suffix group index `g in 0..=k` for `position` (`consumer > position`).
    fn group_at(&self, position: usize) -> usize {
        self.group_consumers
            .partition_point(|&consumer| consumer <= position)
    }

    /// Returns the compact [`ConsumedCutoff`] for `{ key | consumer > position }`.
    #[cfg(test)]
    pub(crate) fn cutoff_at(&self, position: usize) -> ConsumedCutoff {
        let group = self.group_at(position);
        ConsumedCutoff {
            history_timeline_id: self.history_timeline_id,
            suffix_start: self.group_starts[group],
        }
    }

    /// Returns the content-ordered [`ConsumedRank`] for `{ key | consumer > position }`.
    #[cfg(test)]
    pub(crate) fn rank_at(&self, position: usize) -> ConsumedRank {
        let group = self.group_at(position);
        self.rank_of_group[group]
    }

    /// Maps a [`ConsumedCutoff`] belonging to this timeline to its [`ConsumedRank`].
    #[cfg(test)]
    pub(crate) fn rank_of_cutoff(&self, cutoff: ConsumedCutoff) -> Option<ConsumedRank> {
        if cutoff.history_timeline_id() != self.history_timeline_id {
            return None;
        }
        let group = self
            .group_starts
            .binary_search(&cutoff.suffix_start())
            .ok()?;
        self.rank_of_group.get(group).copied()
    }

    /// Maps a [`ConsumedRank`] belonging to this timeline back to its [`ConsumedCutoff`].
    pub(crate) fn cutoff_of_rank(&self, rank: ConsumedRank) -> Option<ConsumedCutoff> {
        let idx = usize::try_from(rank.0).ok()?;
        let &suffix_start = self.suffix_start_of_rank.get(idx)?;
        Some(ConsumedCutoff {
            history_timeline_id: self.history_timeline_id,
            suffix_start,
        })
    }

    /// Iterates the consumed keys for `cutoff` if it belongs to this timeline.
    pub(crate) fn keys_of_cutoff(
        &self,
        cutoff: ConsumedCutoff,
    ) -> Option<impl Iterator<Item = u64> + '_> {
        if cutoff.history_timeline_id() != self.history_timeline_id {
            return None;
        }
        let start = usize::try_from(cutoff.suffix_start()).ok()?;
        let slice = self.events.get(start..)?;
        Some(slice.iter().map(|event| event.key))
    }

    /// Materializes `rank` into a `BTreeSet<u64>` on demand (for `stored_states` handoff).
    pub(crate) fn materialize_rank(&self, rank: ConsumedRank) -> BTreeSet<u64> {
        if rank == ConsumedRank::EMPTY {
            return BTreeSet::new();
        }
        self.cutoff_of_rank(rank)
            .and_then(|cutoff| self.keys_of_cutoff(cutoff))
            .map(Iterator::collect)
            .unwrap_or_default()
    }

    /// Materializes a [`RankedWant`] into a `stored_states::Want` on demand.
    #[cfg(test)]
    pub(crate) fn materialize_want(&self, want: RankedWant) -> Want {
        Want {
            state: want.state,
            consumed: self.materialize_rank(want.content_rank),
        }
    }

    /// Materializes a slice of reach-truncated targets and a unique `wanted` set
    /// for handing off to `stored_states`, materializing each distinct rank at most once.
    pub(crate) fn materialize_handoff(
        &self,
        ranked_wanted: impl IntoIterator<Item = RankedWant>,
        ranked_targets: &[Option<RankedWant>],
    ) -> (BTreeSet<Want>, Vec<Option<Want>>) {
        let mut rank_cache = FastMap::<ConsumedRank, BTreeSet<u64>>::default();
        let mut get_set = |rank: ConsumedRank| -> BTreeSet<u64> {
            if rank == ConsumedRank::EMPTY {
                return BTreeSet::new();
            }
            rank_cache
                .entry(rank)
                .or_insert_with(|| self.materialize_rank(rank))
                .clone()
        };

        let mut unique_ranked = BTreeSet::new();
        unique_ranked.extend(ranked_wanted);
        let wanted = unique_ranked
            .into_iter()
            .map(|want| Want {
                state: want.state,
                consumed: get_set(want.content_rank),
            })
            .collect::<BTreeSet<_>>();

        let targets = ranked_targets
            .iter()
            .map(|target| {
                target.map(|want| Want {
                    state: want.state,
                    consumed: get_set(want.content_rank),
                })
            })
            .collect::<Vec<_>>();

        (wanted, targets)
    }

    /// Cursor optimized for monotonically non-increasing timeline positions
    /// (`O(1)` amortized per lookup; falls back to `O(log k)` if non-monotone).
    pub(crate) fn cursor_descending(&self) -> DescendingCursor<'_> {
        DescendingCursor {
            timeline: self,
            group: self.group_consumers.len(),
            last_position: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn event_count(&self) -> usize {
        self.events.len()
    }

    #[cfg(test)]
    pub(crate) fn unique_rank_count(&self) -> usize {
        self.suffix_start_of_rank.len()
    }

    #[cfg(test)]
    pub(crate) fn estimated_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.events.capacity() * std::mem::size_of::<ConsumedEvent>()
            + self.group_consumers.capacity() * std::mem::size_of::<usize>()
            + self.group_starts.capacity() * std::mem::size_of::<u32>()
            + self.rank_of_group.capacity() * std::mem::size_of::<ConsumedRank>()
            + self.suffix_start_of_rank.capacity() * std::mem::size_of::<u32>()
    }
}

pub(crate) struct DescendingCursor<'a> {
    timeline: &'a ConsumedTimeline,
    group: usize,
    last_position: Option<usize>,
}

impl DescendingCursor<'_> {
    pub(crate) fn rank_at(&mut self, position: usize) -> ConsumedRank {
        if self.last_position.is_some_and(|prev| position > prev) {
            self.group = self.timeline.group_at(position);
        } else {
            while let Some(prev_group) = self.group.checked_sub(1) {
                if self.timeline.group_consumers[prev_group] > position {
                    self.group = prev_group;
                } else {
                    break;
                }
            }
        }
        self.last_position = Some(position);
        self.timeline.rank_of_group[self.group]
    }
}

/// Compact planned wants across all histories for a scope.
pub(crate) struct PlannedWants {
    pub(crate) timelines: Vec<ConsumedTimeline>,
    pub(crate) rows: Vec<Vec<Option<RankedWant>>>,
}

impl PlannedWants {
    #[cfg(test)]
    pub(crate) fn materialize_all(&self) -> Vec<Vec<Option<Want>>> {
        self.rows
            .iter()
            .map(|row| {
                row.iter()
                    .zip(&self.timelines)
                    .map(|(want, timeline)| want.map(|want| timeline.materialize_want(want)))
                    .collect()
            })
            .collect()
    }
}

/// Computes the exact lexicographic `BTreeSet<u64>` ordering of strictly nested
/// non-empty suffix sets `S_0 ⊃ S_1 ⊃ ... ⊃ S_{k-1}` in `O(k log k)` time and
/// `O(k)` memory without materializing any subset.
///
/// Proof: For `i < j`, `S_i ⊃ S_j`, and `d = min(S_i \ S_j) = min_{i <= t < j} batch_min[t]`.
/// Because `S_i` and `S_j` agree on all elements `< d`, `S_j < S_i` iff `S_j`
/// has no element `> d` (i.e. `suffix_max[j] < d`), and `S_i < S_j` otherwise.
/// Splitting `[l, r]` at `m = argmin_{l <= t < r} batch_min[t]` partitions
/// `[m+1, r]` cleanly by the monotone `suffix_max` threshold `p`, yielding
/// `[p..=r] < [l..=m] < [(m+1)..p]`.
fn lexicographic_suffix_order(
    batch_min: &[u64],
    suffix_max: &[u64],
) -> Result<Vec<usize>, CodecError> {
    let k = batch_min.len();
    if k == 0 {
        return Ok(Vec::new());
    }
    if k == 1 {
        return Ok(vec![0]);
    }

    // Iterative segment tree storing `(min_key, index)` over `0..k`.
    let tree_len = k.checked_mul(2).ok_or_else(|| {
        CodecError::malformed("F3D consumed body timeline segment tree size overflow")
    })?;
    let mut tree: Vec<(u64, usize)> = (0..tree_len).map(|_| (u64::MAX, usize::MAX)).collect();
    for (idx, &min_key) in batch_min.iter().enumerate() {
        let leaf = k.checked_add(idx).ok_or_else(|| {
            CodecError::malformed("F3D consumed body timeline segment index overflow")
        })?;
        tree[leaf] = (min_key, idx);
    }
    for pos in (1..k).rev() {
        let left_child = pos.checked_mul(2).ok_or_else(|| {
            CodecError::malformed("F3D consumed body timeline segment index overflow")
        })?;
        let right_child = left_child.checked_add(1).ok_or_else(|| {
            CodecError::malformed("F3D consumed body timeline segment index overflow")
        })?;
        tree[pos] = tree[left_child].min(tree[right_child]);
    }

    let argmin = |mut left: usize, mut right: usize| -> Result<usize, CodecError> {
        let mut best = (batch_min[left], left);
        left = left.checked_add(k).ok_or_else(|| {
            CodecError::malformed("F3D consumed body timeline segment index overflow")
        })?;
        right = right.checked_add(k).ok_or_else(|| {
            CodecError::malformed("F3D consumed body timeline segment index overflow")
        })?;
        while left < right {
            if (left & 1) == 1 {
                let candidate = tree[left];
                if candidate < best {
                    best = candidate;
                }
                left = left.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("F3D consumed body timeline segment index overflow")
                })?;
            }
            if (right & 1) == 1 {
                right = right.checked_sub(1).ok_or_else(|| {
                    CodecError::malformed("F3D consumed body timeline segment index underflow")
                })?;
                let candidate = tree[right];
                if candidate < best {
                    best = candidate;
                }
            }
            left = left.checked_shr(1).ok_or_else(|| {
                CodecError::malformed("F3D consumed body timeline segment shift overflow")
            })?;
            right = right.checked_shr(1).ok_or_else(|| {
                CodecError::malformed("F3D consumed body timeline segment shift overflow")
            })?;
        }
        Ok(best.1)
    };

    let mut order = Vec::with_capacity(k);
    let mut stack = Vec::with_capacity(k.min(64));
    let last_idx = k.checked_sub(1).ok_or_else(|| {
        CodecError::malformed("F3D consumed body timeline segment index underflow")
    })?;
    stack.push((0_usize, last_idx));
    while let Some((l, r)) = stack.pop() {
        if l == r {
            order.push(l);
            continue;
        }
        let m = argmin(l, r)?;
        let min_key = batch_min[m];
        let next_m = m.checked_add(1).ok_or_else(|| {
            CodecError::malformed("F3D consumed body timeline segment index overflow")
        })?;
        let tail = &suffix_max[next_m..=r];
        let offset = tail.partition_point(|&mx| mx >= min_key);
        let p = next_m.checked_add(offset).ok_or_else(|| {
            CodecError::malformed("F3D consumed body timeline partition index overflow")
        })?;
        // Emit order: [p..=r], then [l..=m], then [(m+1)..p].
        // Push in reverse order onto LIFO stack.
        if next_m < p {
            let p_prev = p.checked_sub(1).ok_or_else(|| {
                CodecError::malformed("F3D consumed body timeline partition index underflow")
            })?;
            stack.push((next_m, p_prev));
        }
        stack.push((l, m));
        if p <= r {
            stack.push((p, r));
        }
    }
    Ok(order)
}
