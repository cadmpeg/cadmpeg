// SPDX-License-Identifier: Apache-2.0
//! Transactional resource accounting for independent decode tasks.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::{Cell, RefCell};

use super::fork::ForkAccount;
use super::tree::XmlNote;
use super::{
    DecodeArena, DecodeContext, DecodeDemand, DecodePolicy, ExpandSpec, ResourceDimension,
    ResourceLimit, SpaceId,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BudgetState {
    pub(super) policy: DecodePolicy,
    pub(super) input: u64,
    pub(super) decompressed: u64,
    pub(super) retained: u64,
    pub(super) entities: u64,
    pub(super) depth: u64,
    pub(super) fuse: Option<ResourceLimit>,
    pub(super) xml_notes: Vec<XmlNote>,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Event {
    Charge(ResourceDimension, u64, &'static str),
    Leave,
    Available(u64),
    Allowance(u64),
    AllowanceUse(u64, u64),
    Expand(ExpandSpec),
    Space(usize),
    Batch(Charges),
    Xml(XmlNote),
    OptionalOutput {
        bytes: u64,
        entities: u64,
        operation: &'static str,
        refusal: Option<ResourceLimit>,
    },
    Begin,
    End {
        refused: bool,
    },
}

impl Event {
    fn is_batchable(self) -> bool {
        match self {
            Self::Charge(dimension, _, _) => !matches!(dimension, ResourceDimension::InputBytes),
            Self::Leave | Self::Batch(_) => true,
            Self::Available(_)
            | Self::Allowance(_)
            | Self::AllowanceUse(..)
            | Self::Expand(_)
            | Self::Space(_)
            | Self::Xml(_)
            | Self::OptionalOutput { .. }
            | Self::Begin
            | Self::End { .. } => false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Charges {
    amounts: [u64; 3],
    depth: i64,
    peak: i64,
    minimum: i64,
}

impl Charges {
    fn merge(&mut self, event: Event) -> bool {
        match event {
            Event::Charge(dimension, amount, _) => {
                let slot = match dimension {
                    ResourceDimension::DecompressedBytes => 0,
                    ResourceDimension::RetainedBytes => 1,
                    ResourceDimension::Entities => 2,
                    ResourceDimension::RecursionDepth => {
                        let Ok(delta) = i64::try_from(amount) else {
                            return false;
                        };
                        let Some(depth) = self.depth.checked_add(delta) else {
                            return false;
                        };
                        self.depth = depth;
                        self.peak = self.peak.max(depth);
                        return true;
                    }
                    ResourceDimension::InputBytes => return false,
                };
                let Some(total) = self.amounts[slot].checked_add(amount) else {
                    return false;
                };
                self.amounts[slot] = total;
                true
            }
            Event::Leave => {
                let Some(depth) = self.depth.checked_sub(1) else {
                    return false;
                };
                self.depth = depth;
                self.minimum = self.minimum.min(depth);
                true
            }
            Event::Batch(next) => match self.then(next) {
                Some(joined) => {
                    *self = joined;
                    true
                }
                None => false,
            },
            _ => false,
        }
    }
}

pub(super) fn record(events: &mut Vec<Event>, event: Event) {
    if !event.is_batchable() {
        events.push(event);
        return;
    }
    let mut batch = match events.last() {
        Some(Event::Batch(batch)) => *batch,
        _ => Charges::default(),
    };
    if !batch.merge(event) {
        events.push(event);
    } else if let Some(Event::Batch(last)) = events.last_mut() {
        *last = batch;
    } else {
        events.push(Event::Batch(batch));
    }
}

#[derive(Debug, Default)]
pub(super) struct Trace {
    events: RefCell<Option<Vec<Event>>>,
    recording: Cell<bool>,
    open: Cell<bool>,
    batch: Cell<Charges>,
}

impl Trace {
    #[inline]
    pub(super) fn record(&self, event: Event) {
        if !self.recording.get() {
            return;
        }
        if self.open.get() {
            let mut batch = self.batch.get();
            if batch.merge(event) {
                self.batch.set(batch);
                return;
            }
            self.push(event);
            return;
        }
        if !event.is_batchable() {
            self.push(event);
            return;
        }
        if let Some(events) = self.events.borrow_mut().as_mut() {
            record(events, event);
            if matches!(events.last(), Some(Event::Batch(_))) {
                if let Some(Event::Batch(batch)) = events.pop() {
                    self.batch.set(batch);
                    self.open.set(true);
                }
            }
        }
    }

    pub(super) fn take(&self) -> Option<Vec<Event>> {
        self.replace(None)
    }

    pub(super) fn replace(&self, events: Option<Vec<Event>>) -> Option<Vec<Event>> {
        self.close_group();
        self.recording.set(events.is_some());
        self.events.replace(events)
    }

    fn close_group(&self) {
        if self.open.replace(false) {
            if let Some(events) = self.events.borrow_mut().as_mut() {
                events.push(Event::Batch(self.batch.get()));
            }
        }
    }

    fn push(&self, event: Event) {
        self.close_group();
        if let Some(events) = self.events.borrow_mut().as_mut() {
            events.push(event);
        }
    }
}

impl Charges {
    /// The charges of `self` followed by those of `next`, or `None` on
    /// overflow. Replay accepts the result exactly when it accepts `self` and
    /// then `next`: the counters only grow and keep the same limits between
    /// two adjacent groups, and the depth bounds are taken over both groups.
    fn then(self, next: Self) -> Option<Self> {
        let mut amounts = self.amounts;
        for (total, amount) in amounts.iter_mut().zip(next.amounts) {
            *total = total.checked_add(amount)?;
        }
        Some(Self {
            amounts,
            depth: self.depth.checked_add(next.depth)?,
            peak: self.peak.max(self.depth.checked_add(next.peak)?),
            minimum: self.minimum.min(self.depth.checked_add(next.minimum)?),
        })
    }

    fn replay(self, candidate: &DecodeContext<'_>) -> bool {
        let Ok(initial) = i64::try_from(candidate.budget.state().depth) else {
            return false;
        };
        let (Some(minimum), Some(maximum), Some(final_depth)) = (
            initial.checked_add(self.minimum),
            initial.checked_add(self.peak),
            initial.checked_add(self.depth),
        ) else {
            return false;
        };
        let (Ok(maximum), Ok(final_depth)) = (u64::try_from(maximum), u64::try_from(final_depth))
        else {
            return false;
        };
        if minimum < 0 || maximum > candidate.policy().limits.max_recursion_depth {
            return false;
        }
        for (dimension, amount) in [
            ResourceDimension::DecompressedBytes,
            ResourceDimension::RetainedBytes,
            ResourceDimension::Entities,
        ]
        .into_iter()
        .zip(self.amounts)
        {
            if candidate
                .budget
                .replay_charge(dimension, amount, "replay decode charge group")
                .is_err()
            {
                return false;
            }
        }
        let mut state = candidate.budget.state();
        state.depth = final_depth;
        candidate.budget.restore(&state);
        true
    }
}

struct Group {
    state: BudgetState,
    derived_spaces: usize,
    spaces: DecodeSpaceRebinding,
    allowance_delta: i128,
    exact_observation: bool,
    refused: bool,
}

/// Why [`DecodeContext::try_transaction`] left its context unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rollback<E> {
    /// The work returned this error, and no charge of it was refused.
    Failed(E),
    /// A charge of the work was refused, or the context did not accept the
    /// work's resource operations.
    Unfit,
}

/// Immutable resource state from which independent decode tasks can start.
///
/// A resumed task owns its counters and arena. Its work does not charge the
/// original context until that context accepts the task's trace.
#[derive(Debug, Clone)]
pub struct DecodeCheckpoint {
    pub(super) state: BudgetState,
    demand: DecodeDemand,
    spaces: usize,
}

/// Charge totals between ordered budget observations and expansion boundaries.
/// A refused group causes the caller to execute the original operations.
#[derive(Debug, Clone)]
pub struct DecodeTrace {
    events: Vec<Event>,
    refused: bool,
}

struct TraceCapture<'a> {
    slot: &'a Trace,
    outer: Option<Vec<Event>>,
}

impl TraceCapture<'_> {
    fn finish(mut self, refused: bool) -> DecodeTrace {
        let events = self.slot.take().unwrap_or_default();
        if let Some(outer) = &mut self.outer {
            for &event in &events {
                record(outer, event);
            }
        }
        DecodeTrace::new(events, refused)
    }
}

impl Drop for TraceCapture<'_> {
    fn drop(&mut self) {
        if let (Some(outer), Some(events)) = (&mut self.outer, self.slot.take()) {
            for event in events {
                record(outer, event);
            }
        }
        self.slot.replace(self.outer.take());
    }
}

/// Rebinds a task's derived address spaces at its composition position.
#[derive(Debug, Clone, Copy)]
pub struct DecodeSpaceRebinding {
    old_start: usize,
    new_start: usize,
    count: usize,
}

impl DecodeSpaceRebinding {
    /// Whether every address-space identifier retains its value.
    pub fn is_identity(&self) -> bool {
        self.count == 0 || self.old_start == self.new_start
    }

    /// Rebinds a task-owned space, returning `None` if the rebound identifier
    /// would overflow `usize`. Spaces from before the task retain their IDs.
    #[must_use]
    pub fn try_rebind(&self, space: SpaceId) -> Option<SpaceId> {
        let Some(relative) = space.index().checked_sub(self.old_start) else {
            return Some(space);
        };
        if relative >= self.count {
            return Some(space);
        }
        self.new_start
            .checked_add(relative)
            .map(SpaceId::from_index)
    }

    /// Rebinds a task-owned space. Spaces from before the task retain their IDs.
    ///
    /// Prefer [`Self::try_rebind`] when the caller can handle overflow of the
    /// rebound identifier.
    pub fn rebind(&self, space: &mut SpaceId) {
        if let Some(rebound) = self.try_rebind(*space) {
            *space = rebound;
        }
    }
}

impl DecodeTrace {
    fn new(mut events: Vec<Event>, refused: bool) -> Self {
        if refused {
            events.clear();
        }
        events.shrink_to_fit();
        Self { events, refused }
    }

    /// Whether the recorded work was refused. A refused trace holds no
    /// operations, and no context accepts it: the caller executes the
    /// original work instead.
    #[must_use]
    pub fn is_refused(&self) -> bool {
        self.refused
    }

    /// The `[decompressed, retained, entities]` totals and maximum recursion
    /// depth peak of an unrefused trace that holds only balanced charges, or
    /// `None` where the trace has other operations.
    pub fn additive_charges(&self) -> Option<([u64; 3], u64)> {
        if self.refused {
            return None;
        }
        match self.events.as_slice() {
            [] => Some(([0, 0, 0], 0)),
            [Event::Batch(charges)] if charges.depth == 0 && charges.minimum == 0 => {
                u64::try_from(charges.peak)
                    .ok()
                    .map(|peak| (charges.amounts, peak))
            }
            _ => None,
        }
    }

    /// Storage estimate: event count times the event type size, excluding allocator overhead.
    pub fn retained_bytes_estimate(&self) -> u64 {
        super::u64_from_index(std::mem::size_of_val(self.events.as_slice()))
    }
}

impl DecodeCheckpoint {
    /// Starts an independent task and records its resource operations.
    pub fn resume<'a>(&self, arena: &'a DecodeArena) -> DecodeContext<'a> {
        let ctx = DecodeContext::new(arena, &self.state.policy, self.demand);
        ctx.budget.restore(&self.state);
        ctx.derived_spaces.set(self.spaces);
        ctx.budget.trace.replace(Some(Vec::new()));
        ctx
    }
}

impl<'a> DecodeContext<'a> {
    /// Runs work in a caller-owned arena and commits all resource state.
    /// The arena can be dropped after the returned owned value no longer needs it.
    /// Charges, refusal state, address spaces and trace order remain cumulative.
    /// The work reads this context's companions and renders into its spool.
    pub fn with_arena<'b, T>(
        &self,
        arena: &'b DecodeArena,
        work: impl FnOnce(&DecodeContext<'b>) -> T,
    ) -> T
    where
        'a: 'b,
    {
        self.lend(&self.checkpoint(), arena, work)
    }

    /// Runs `work` as a transaction on a task context in `arena`, and
    /// applies its resource operations to this context only where it
    /// returns `Ok` and no charge of it was refused.
    ///
    /// The task starts from this context's counters and has no companion
    /// file source and no spool. On a fork of [`Self::fork_each`], the task
    /// draws its charges from the fan-out's pool as it makes them, so tasks
    /// that run at once on several forks never hold together more than the
    /// session had left; a task rolled back gives its draws back, and a
    /// task that the pool cannot pay abandons the fork. Where this context
    /// records its operations, a rolled-back task records its own with the
    /// outcome, so that a context that later replays them accepts them only
    /// where the task has the same outcome there.
    ///
    /// # Errors
    ///
    /// [`Rollback::Failed`] with the error of `work`, or
    /// [`Rollback::Unfit`] where a charge was refused or this context did
    /// not accept the operations. This context's counters are unchanged in
    /// both cases.
    pub fn try_transaction<'b, T, E>(
        &self,
        arena: &'b DecodeArena,
        work: impl FnOnce(&DecodeContext<'b>) -> Result<T, E>,
    ) -> Result<T, Rollback<E>>
    where
        'a: 'b,
    {
        let mut local = self.checkpoint().resume(arena);
        local.budget.fork.clone_from(&self.budget.fork);
        let before = self.budget.pooled();
        let out = work(&local);
        let fork = self.budget.fork.as_deref();
        if fork.is_some_and(ForkAccount::abandoned) {
            return Err(Rollback::Unfit);
        }
        let refused = local.resource_refusal().is_some();
        let events = local.budget.trace.take().unwrap_or_default();
        let rollback = match out {
            Ok(value) if !refused => {
                let trace = DecodeTrace::new(events, false);
                let accepted = match fork {
                    Some(_) => self.accept_fork(&trace),
                    None => self.accept_trace(&trace),
                };
                if accepted {
                    return Ok(value);
                }
                if let Some(fork) = fork {
                    fork.abandon();
                }
                return Err(Rollback::Unfit);
            }
            Ok(_) => Rollback::Unfit,
            Err(_) if refused => Rollback::Unfit,
            Err(error) => Rollback::Failed(error),
        };
        if let Some(fork) = fork {
            let after = local.budget.pooled();
            fork.refund(std::array::from_fn(|slot| {
                debug_assert!(after[slot] >= before[slot]);
                if after[slot] >= before[slot] {
                    after[slot].abs_diff(before[slot])
                } else {
                    0
                }
            }));
        }
        self.budget.record(Event::Begin);
        for event in events {
            self.budget.record(event);
        }
        self.budget.record(Event::End { refused });
        Err(rollback)
    }

    /// Runs `work` as [`Self::with_arena`] does, with nesting held to
    /// `max_recursion_depth` in place of the policy's ceiling.
    pub fn with_arena_nesting<'b, T>(
        &self,
        arena: &'b DecodeArena,
        max_recursion_depth: u64,
        work: impl FnOnce(&DecodeContext<'b>) -> T,
    ) -> T
    where
        'a: 'b,
    {
        let mut checkpoint = self.checkpoint();
        checkpoint.state.policy.limits.max_recursion_depth = max_recursion_depth;
        self.lend(&checkpoint, arena, work)
    }

    fn lend<'b, T>(
        &self,
        checkpoint: &DecodeCheckpoint,
        arena: &'b DecodeArena,
        work: impl FnOnce(&DecodeContext<'b>) -> T,
    ) -> T
    where
        'a: 'b,
    {
        let mut local = checkpoint.resume(arena);
        local.budget.fork.clone_from(&self.budget.fork);
        local.companions = self.companions;
        local.spool = self.spool;
        local.source_image.clone_from(&self.source_image);
        local.budget.trace.replace(self.budget.trace.take());
        let result = work(&local);
        self.budget.restore(&local.budget.state());
        self.derived_spaces.set(local.derived_spaces.get());
        self.budget.trace.replace(local.budget.trace.take());
        result
    }

    /// Reads an optional-enrichment allowance whose threshold decisions are
    /// recorded with [`Self::observe_retained_allowance`].
    pub fn retained_allowance(&self) -> u64 {
        let available = self.budget.retained_available();
        self.budget.record(Event::Allowance(available));
        available
    }

    /// Records a threshold decision against a previously read allowance.
    /// Each optional-output decision must be recorded. This also marks the
    /// preceding `retained_bytes_available` read as a threshold observation.
    pub fn observe_retained_allowance(&self, remaining: u64, requested: u64) {
        self.budget
            .record(Event::AllowanceUse(remaining, requested));
    }

    /// Captures the current counters without sharing mutable decode state.
    pub fn checkpoint(&self) -> DecodeCheckpoint {
        DecodeCheckpoint {
            state: self.budget.state(),
            demand: self.demand(),
            spaces: self.derived_spaces.get(),
        }
    }

    /// Runs work against this context and captures its resource operations.
    /// An enclosing recording receives these operations in order. Work that
    /// uses this method leaves its recording active until it returns.
    pub fn record_trace<T>(&self, work: impl FnOnce() -> T) -> (T, DecodeTrace) {
        let slot = &self.budget.trace;
        let capture = TraceCapture {
            slot,
            outer: slot.replace(Some(Vec::new())),
        };
        let result = work();
        (result, capture.finish(self.resource_refusal().is_some()))
    }

    /// Ends recording for a task started with [`DecodeCheckpoint::resume`].
    pub fn take_trace(&self) -> DecodeTrace {
        let events = self.budget.trace.take().unwrap_or_default();
        DecodeTrace::new(events, self.resource_refusal().is_some())
    }

    /// Applies a task's operations as one transaction.
    ///
    /// Returns false without changing this context if a charge refuses, a
    /// budget observation changes, or derived address spaces need rebinding.
    /// The caller must then execute the task against this context. This also
    /// preserves budget-dependent optional output and the exact refusal site.
    pub fn accept_trace(&self, trace: &DecodeTrace) -> bool {
        self.accept_trace_rebinding(trace, DecodeSpaceRebinding::is_identity)
    }

    /// Applies the summed `[decompressed, retained, entities]` charges and
    /// maximum recursion depth peak of additive unit traces as one batch.
    ///
    /// Returns false without changing this context if any charge or depth
    /// check refuses or the fork pool cannot pay the growth.
    pub fn accept_additive_summary(&self, amounts: [u64; 3], max_peak: u64) -> bool {
        if self.resource_refusal().is_some() {
            return false;
        }
        let Ok(peak) = i64::try_from(max_peak) else {
            return false;
        };
        let batch = Charges {
            amounts,
            depth: 0,
            peak,
            minimum: 0,
        };
        let arena = DecodeArena::new();
        let candidate = self.checkpoint().resume(&arena);
        candidate.budget.trace.replace(None);
        if !batch.replay(&candidate)
            || !self
                .budget
                .draw_growth(self.budget.pooled(), candidate.budget.pooled())
        {
            return false;
        }
        self.budget.record(Event::Batch(batch));
        self.budget.restore(&candidate.budget.state());
        true
    }

    /// Applies a task's operations and rebinds its owned address-space IDs.
    ///
    /// `rebind` runs after all resource checks pass. It must rebind each escaped
    /// task-owned space and return true, or return false with the output unchanged.
    /// A false result leaves this context unchanged. A resource refusal requires
    /// the caller to execute the task at its composition position.
    pub fn accept_trace_rebinding(
        &self,
        trace: &DecodeTrace,
        rebind: impl FnOnce(&DecodeSpaceRebinding) -> bool,
    ) -> bool {
        self.accept(trace, rebind, true)
    }

    pub(super) fn accept_fork(&self, trace: &DecodeTrace) -> bool {
        self.accept(trace, DecodeSpaceRebinding::is_identity, false)
    }

    fn accept(
        &self,
        trace: &DecodeTrace,
        rebind: impl FnOnce(&DecodeSpaceRebinding) -> bool,
        draw: bool,
    ) -> bool {
        if trace.refused || self.resource_refusal().is_some() {
            return false;
        }
        let arena = DecodeArena::new();
        let candidate = self.checkpoint().resume(&arena);
        candidate.budget.trace.replace(None);
        let mut allowance_delta = 0_i128;
        let mut exact_observation = false;
        let mut spaces = DecodeSpaceRebinding {
            old_start: 0,
            new_start: 0,
            count: 0,
        };
        let mut groups: Vec<Group> = Vec::new();
        let mut skipped = 0_usize;
        for event in &trace.events {
            if skipped > 0 {
                match event {
                    Event::Begin => {
                        let Some(next) = skipped.checked_add(1) else {
                            return false;
                        };
                        skipped = next;
                    }
                    Event::End { .. } if skipped > 1 => skipped = skipped.abs_diff(1),
                    Event::End { .. } => skipped = 0,
                    _ => {}
                }
                if skipped > 0 {
                    continue;
                }
            }
            let accepted = match *event {
                Event::Begin => {
                    groups.push(Group {
                        state: candidate.budget.state(),
                        derived_spaces: candidate.derived_spaces.get(),
                        spaces,
                        allowance_delta,
                        exact_observation,
                        refused: false,
                    });
                    true
                }
                Event::End { refused } => {
                    let Some(group) = groups.pop() else {
                        return false;
                    };
                    candidate.budget.restore(&group.state);
                    candidate.derived_spaces.set(group.derived_spaces);
                    spaces = group.spaces;
                    allowance_delta = group.allowance_delta;
                    exact_observation = group.exact_observation;
                    group.refused == refused
                }
                Event::Batch(batch) => batch.replay(&candidate),
                Event::Charge(dimension, amount, operation) => candidate
                    .budget
                    .replay_charge(dimension, amount, operation)
                    .is_ok(),
                Event::Leave => {
                    candidate.budget.leave();
                    true
                }
                Event::Available(available) | Event::Allowance(available) => {
                    if exact_observation {
                        return false;
                    }
                    let Some(delta) = i128::from(candidate.budget.retained_available())
                        .checked_sub(i128::from(available))
                    else {
                        return false;
                    };
                    allowance_delta = delta;
                    exact_observation =
                        matches!(event, Event::Available(_)) && allowance_delta != 0;
                    true
                }
                Event::AllowanceUse(remaining, requested) => {
                    exact_observation = false;
                    let Some(adjusted) = i128::from(remaining).checked_add(allowance_delta) else {
                        return false;
                    };
                    (adjusted >= i128::from(requested)) == (remaining >= requested)
                }
                Event::OptionalOutput {
                    bytes,
                    entities,
                    operation,
                    refusal,
                } => candidate.admit_optional(bytes, entities, operation).err() == refusal,
                Event::Expand(spec) => candidate.admit_expand(spec).is_ok(),
                Event::Xml(note) => {
                    candidate.budget.merge_xml(note);
                    true
                }
                Event::Space(expected) => {
                    let Some(old_next) = expected.checked_add(1) else {
                        return false;
                    };
                    let Some(new_next) = candidate.derived_spaces.get().checked_add(1) else {
                        return false;
                    };
                    if spaces.count == 0 {
                        spaces.old_start = old_next;
                        spaces.new_start = new_next;
                    }
                    if old_next.checked_sub(spaces.old_start) != Some(spaces.count) {
                        return false;
                    }
                    let Some(next_count) = spaces.count.checked_add(1) else {
                        return false;
                    };
                    spaces.count = next_count;
                    candidate.derived_spaces.set(new_next);
                    true
                }
            };
            if !accepted {
                let charge = matches!(
                    event,
                    Event::Batch(_) | Event::Charge(..) | Event::Expand(_)
                );
                match groups.last_mut() {
                    Some(group) if charge => {
                        group.refused = true;
                        skipped = 1;
                    }
                    _ => return false,
                }
            }
        }
        if !groups.is_empty() || exact_observation {
            return false;
        }
        let Some(rebound) = trace
            .events
            .iter()
            .copied()
            .map(|event| rebind_space_event(event, &spaces))
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        if draw
            && !self
                .budget
                .draw_growth(self.budget.pooled(), candidate.budget.pooled())
            || !rebind(&spaces)
        {
            return false;
        }
        for event in rebound {
            self.budget.record(event);
        }
        self.budget.restore(&candidate.budget.state());
        self.derived_spaces.set(candidate.derived_spaces.get());
        true
    }
}

fn rebind_space_event(event: Event, spaces: &DecodeSpaceRebinding) -> Option<Event> {
    let Event::Space(expected) = event else {
        return Some(event);
    };
    let space = spaces.try_rebind(SpaceId::from_index(expected.checked_add(1)?))?;
    Some(Event::Space(space.index().checked_sub(1)?))
}

#[cfg(test)]
mod tests;
