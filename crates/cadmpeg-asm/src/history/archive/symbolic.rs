// SPDX-License-Identifier: Apache-2.0
//! Symbolic pre-archive walk of a history's entity versions.
//!
//! Before the physical active prefix of a stream is validated, its active
//! count is only a claim: a small malformed history with one archived
//! revision `100_000_000` claims a hundred million active slots. The
//! symbolic map stands for the identity map `0..active_count` and stores
//! only the slots the walk has changed, so the walk takes `O(changes)` time
//! and memory whatever the claimed count.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use super::super::{DeltaStateView, EntityVersionWalker, VersionMap};
use crate::fast_hash::FastMap;

/// Slot-to-revision map that is the identity on `0..active_count` except for
/// the slots it overrides.
#[derive(Debug, Clone)]
pub struct SymbolicVersions {
    active_count: i64,
    overrides: FastMap<i64, Option<i64>>,
    len: u64,
}

impl SymbolicVersions {
    /// The identity map `{id: id}` over `0..active_count`, in `O(1)` memory.
    #[must_use]
    pub fn new(active_count: i64) -> Self {
        Self {
            active_count,
            overrides: FastMap::default(),
            len: u64::try_from(active_count.max(0)).unwrap_or(0),
        }
    }

    /// Number of live slots.
    #[must_use]
    pub const fn len(&self) -> u64 {
        self.len
    }

    /// Whether no slot is live.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Number of slots the map stores explicitly.
    #[must_use]
    pub fn override_count(&self) -> usize {
        self.overrides.len()
    }

    /// Revision of `slot`, if live.
    #[must_use]
    pub fn get(&self, slot: i64) -> Option<i64> {
        match self.overrides.get(&slot) {
            Some(&revision) => revision,
            None => (0..self.active_count).contains(&slot).then_some(slot),
        }
    }
}

impl VersionMap for SymbolicVersions {
    fn identity(active_count: i64) -> Self {
        Self::new(active_count)
    }

    fn contains_slot(&self, slot: i64) -> bool {
        self.get(slot).is_some()
    }

    fn set_slot(&mut self, slot: i64, record: i64) {
        if !self.contains_slot(slot) {
            let Some(next) = self.len.checked_add(1) else {
                return;
            };
            self.len = next;
        }
        self.overrides.insert(slot, Some(record));
    }

    fn remove_slot(&mut self, slot: i64) -> bool {
        if !self.contains_slot(slot) {
            return false;
        }
        let Some(next) = self.len.checked_sub(1) else {
            return false;
        };
        self.len = next;
        if (0..self.active_count).contains(&slot) {
            self.overrides.insert(slot, None);
        } else {
            self.overrides.remove(&slot);
        }
        true
    }

    fn is_origin(&self) -> bool {
        self.len == 1 && self.get(0) == Some(0)
    }
}

/// What the symbolic walk of a history counts for binding admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BindingCensus {
    /// The full walk finished cleanly and ended at `{0: 0}`.
    pub complete: bool,
    /// The changes of every state plus the live slot count at the state
    /// without a `next` link; `None` on overflow.
    pub changed_slots: Option<u64>,
}

/// Walk the state chain over a [`SymbolicVersions`] map and count what history binding admission counts.
/// Memory and time are `O(states + changes)`, independent of `active_count`.
#[must_use]
pub fn symbolic_binding_census(
    states: &[DeltaStateView<'_>],
    active_count: i64,
    archived_ids: &[i64],
) -> BindingCensus {
    let mut walker: EntityVersionWalker<'_, SymbolicVersions> =
        EntityVersionWalker::over(states, active_count, archived_ids);
    let mut changed_slots = Some(0_u64);
    while let Some(ordinal) = walker.next_step() {
        let Some(state) = states.get(ordinal) else {
            continue;
        };
        if state.next_ref.is_none() {
            changed_slots =
                changed_slots.and_then(|total| total.checked_add(walker.versions().len()));
        }
        changed_slots = changed_slots.and_then(|total| {
            total.checked_add(cadmpeg_core::decode::u64_from_index(state.changes.len()))
        });
    }
    BindingCensus {
        complete: walker.complete(),
        changed_slots,
    }
}
