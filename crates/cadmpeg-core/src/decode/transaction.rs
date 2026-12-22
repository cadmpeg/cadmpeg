// SPDX-License-Identifier: Apache-2.0
//! Transactional resource accounting for independent decode tasks.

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
    /// Opens the operations of a rolled-back transaction.
    Begin,
    /// Closes the operations of a rolled-back transaction, which a charge
    /// of them refused or not. Replay restores the counters of its opening.
    End {
        refused: bool,
    },
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Charges {
    amounts: [u64; 3],
    depth: i64,
    peak: i64,
    minimum: i64,
}

pub(super) fn record(events: &mut Vec<Event>, event: Event) {
    let mut batch = match events.last() {
        Some(Event::Batch(batch)) => *batch,
        _ => Charges::default(),
    };
    let compacted = match event {
        Event::Charge(dimension, amount, _) => {
            let index = match dimension {
                ResourceDimension::DecompressedBytes => Some(0),
                ResourceDimension::RetainedBytes => Some(1),
                ResourceDimension::Entities => Some(2),
                ResourceDimension::RecursionDepth => None,
                ResourceDimension::InputBytes => {
                    events.push(event);
                    return;
                }
            };
            if let Some(index) = index {
                batch.amounts[index]
                    .checked_add(amount)
                    .map(|total| batch.amounts[index] = total)
            } else {
                i64::try_from(amount)
                    .ok()
                    .and_then(|delta| batch.depth.checked_add(delta))
                    .map(|depth| {
                        batch.depth = depth;
                        batch.peak = batch.peak.max(depth);
                    })
            }
        }
        Event::Leave => batch.depth.checked_sub(1).map(|depth| {
            batch.depth = depth;
            batch.minimum = batch.minimum.min(depth);
        }),
        Event::Batch(next) => batch.then(next).map(|joined| batch = joined),
        _ => {
            events.push(event);
            return;
        }
    };
    if compacted.is_none() {
        events.push(event);
    } else if let Some(Event::Batch(last)) = events.last_mut() {
        *last = batch;
    } else {
        events.push(Event::Batch(batch));
    }
}

/// The recorded resource operations of a context, or none where it does not
/// record. Charges and leaves extend an open group held in cells, which
/// joins the events when another event or a reader needs them; the events
/// are those that [`record`] would build from the same operations.
#[derive(Debug, Default)]
pub(super) struct Trace {
    events: RefCell<Option<Vec<Event>>>,
    recording: Cell<bool>,
    open: Cell<bool>,
    amounts: [Cell<u64>; 3],
    depth: Cell<i64>,
    peak: Cell<i64>,
    minimum: Cell<i64>,
}

impl Trace {
    #[inline]
    pub(super) fn record(&self, event: Event) {
        if !self.recording.get() {
            return;
        }
        let merged = match event {
            Event::Charge(dimension, amount, _) => match dimension {
                ResourceDimension::InputBytes => return self.push(event),
                ResourceDimension::RecursionDepth => self.enter(amount),
                ResourceDimension::DecompressedBytes => self.add(0, amount),
                ResourceDimension::RetainedBytes => self.add(1, amount),
                ResourceDimension::Entities => self.add(2, amount),
            },
            Event::Leave => {
                self.open_group();
                self.depth.get().checked_sub(1).map(|depth| {
                    self.depth.set(depth);
                    self.minimum.set(self.minimum.get().min(depth));
                })
            }
            Event::Batch(next) => {
                self.open_group();
                self.group().then(next).map(|joined| self.set_group(joined))
            }
            _ => return self.push(event),
        };
        if merged.is_none() {
            self.push(event);
        }
    }

    /// Ends recording and returns the events.
    pub(super) fn take(&self) -> Option<Vec<Event>> {
        self.replace(None)
    }

    /// Records into `events` from now on and returns the events recorded so far.
    pub(super) fn replace(&self, events: Option<Vec<Event>>) -> Option<Vec<Event>> {
        self.close_group();
        self.recording.set(events.is_some());
        self.events.replace(events)
    }

    #[inline]
    fn add(&self, slot: usize, amount: u64) -> Option<()> {
        self.open_group();
        let total = self.amounts[slot].get().checked_add(amount)?;
        self.amounts[slot].set(total);
        Some(())
    }

    #[inline]
    fn enter(&self, amount: u64) -> Option<()> {
        let delta = i64::try_from(amount).ok()?;
        self.open_group();
        let depth = self.depth.get().checked_add(delta)?;
        self.depth.set(depth);
        self.peak.set(self.peak.get().max(depth));
        Some(())
    }

    fn group(&self) -> Charges {
        Charges {
            amounts: self.amounts.each_ref().map(Cell::get),
            depth: self.depth.get(),
            peak: self.peak.get(),
            minimum: self.minimum.get(),
        }
    }

    fn set_group(&self, group: Charges) {
        for (cell, amount) in self.amounts.iter().zip(group.amounts) {
            cell.set(amount);
        }
        self.depth.set(group.depth);
        self.peak.set(group.peak);
        self.minimum.set(group.minimum);
    }

    /// Opens the group that a charge extends: the group that ends the
    /// events, or an empty one.
    #[inline]
    fn open_group(&self) {
        if self.open.get() {
            return;
        }
        let mut events = self.events.borrow_mut();
        let group = match events.as_mut().and_then(|events| events.last()) {
            Some(&Event::Batch(group)) => {
                events.as_mut().and_then(Vec::pop);
                group
            }
            _ => Charges::default(),
        };
        self.set_group(group);
        self.open.set(true);
    }

    fn close_group(&self) {
        if self.open.replace(false) {
            if let Some(events) = self.events.borrow_mut().as_mut() {
                events.push(Event::Batch(self.group()));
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

/// The replay state at the opening of a rolled-back transaction.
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
#[derive(Debug)]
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

    /// Rebinds a task-owned space. Spaces from before the task retain their IDs.
    pub fn rebind(&self, space: &mut SpaceId) {
        if let Some(relative) = space.index().checked_sub(self.old_start) {
            if relative < self.count {
                *space = SpaceId::from_index(self.new_start + relative);
            }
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

    /// Whether the task ended refused, so that no context accepts it.
    pub(super) fn refused(&self) -> bool {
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
            fork.refund(std::array::from_fn(|slot| after[slot] - before[slot]));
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
        self.accept(trace, rebind, true, true)
    }

    /// Applies a task's operations as [`Self::accept_trace`] does, except
    /// that this context does not number the address spaces of the task: a
    /// task whose spaces end with it has the same outcome at every
    /// composition position.
    pub fn accept_trace_detached(&self, trace: &DecodeTrace) -> bool {
        self.accept(trace, |_| true, true, false)
    }

    /// Applies the operations of a fork of this context's fan-out, whose
    /// charges the fork already drew from the pool.
    pub(super) fn accept_fork(&self, trace: &DecodeTrace) -> bool {
        self.accept(trace, DecodeSpaceRebinding::is_identity, false, true)
    }

    /// Applies a task's operations. With `draw`, a forked context draws
    /// the charges they add from its pool. With `number`, this context
    /// numbers the address spaces of the task.
    fn accept(
        &self,
        trace: &DecodeTrace,
        rebind: impl FnOnce(&DecodeSpaceRebinding) -> bool,
        draw: bool,
        number: bool,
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
                    Event::Begin => skipped += 1,
                    Event::End { .. } if skipped > 1 => skipped -= 1,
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
                    allowance_delta =
                        i128::from(candidate.budget.retained_available()) - i128::from(available);
                    exact_observation =
                        matches!(event, Event::Available(_)) && allowance_delta != 0;
                    true
                }
                Event::AllowanceUse(remaining, requested) => {
                    exact_observation = false;
                    let adjusted = i128::from(remaining) + allowance_delta;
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
                    spaces.count += 1;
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
        if !groups.is_empty()
            || exact_observation
            || draw
                && !self
                    .budget
                    .draw_growth(self.budget.pooled(), candidate.budget.pooled())
            || !rebind(&spaces)
        {
            return false;
        }
        for &event in &trace.events {
            self.budget.record(match event {
                Event::Space(_) if !number => continue,
                Event::Space(expected) => {
                    let mut space = SpaceId::from_index(expected + 1);
                    spaces.rebind(&mut space);
                    Event::Space(space.index() - 1)
                }
                event => event,
            });
        }
        self.budget.restore(&candidate.budget.state());
        if number {
            self.derived_spaces.set(candidate.derived_spaces.get());
        }
        true
    }
}

#[cfg(test)]
mod tests;
