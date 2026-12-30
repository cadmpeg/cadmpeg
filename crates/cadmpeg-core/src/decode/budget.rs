// SPDX-License-Identifier: Apache-2.0
//! Resource ceilings for one decode session, and the local work counter.
//!
//! A session counts input bytes, decompressed bytes, retained output bytes,
//! entities, and recursion depth. A refusal in any of them fuses the session:
//! every later charge fails and `finish_session` returns the refusal, unless
//! the refusal is Part-scoped and the part runner that owns it gives the part
//! up (`DecodeContext::run_part`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::CodecError;

use super::fork::{ForkAccount, POOLED};
use super::policy::{
    DecodePolicy, DECOMPRESSED_TOTAL_BASE, DECOMPRESSED_TOTAL_PER_INPUT_BYTE, RETAINED_BASE,
    RETAINED_PER_INPUT_BYTE,
};
use super::tree::XmlNote;
use super::view::u64_from_index;
use crate::error::resource::{LimitScope, ResourceDimension, ResourceFailure, ResourceLimit};

#[derive(Clone, Copy)]
pub(super) enum Charge {
    Input,
    Decompressed,
    Expanded,
    Entities,
}

#[derive(Debug)]
pub(super) struct DecodeBudget {
    policy: DecodePolicy,
    input_bytes: Cell<u64>,
    decompressed: Cell<u64>,
    retained: Cell<u64>,
    entities: Cell<u64>,
    recursion_depth: Cell<u64>,
    fuse: Cell<Option<ResourceLimit>>,
    xml_notes: RefCell<Vec<XmlNote>>,
    pub(super) trace: super::transaction::Trace,
    decompression_allowance: Cell<u64>,
    retained_allowance: Cell<u64>,
    pub(super) fork: Option<Rc<ForkAccount>>,
}

impl DecodeBudget {
    #[inline]
    pub(super) fn record(&self, event: super::transaction::Event) {
        self.trace.record(event);
    }

    pub(super) fn state(&self) -> super::transaction::BudgetState {
        super::transaction::BudgetState {
            policy: self.policy,
            input: self.input_bytes.get(),
            decompressed: self.decompressed.get(),
            retained: self.retained.get(),
            entities: self.entities.get(),
            depth: self.recursion_depth.get(),
            fuse: self.fuse.get(),
            xml_notes: self.xml_notes.borrow().clone(),
        }
    }

    pub(super) fn restore(&self, state: &super::transaction::BudgetState) {
        self.set_input_bytes(state.input);
        self.decompressed.set(state.decompressed);
        self.retained.set(state.retained);
        self.entities.set(state.entities);
        self.recursion_depth.set(state.depth);
        self.fuse.set(state.fuse);
        self.xml_notes.borrow_mut().clone_from(&state.xml_notes);
    }

    pub(super) fn note_xml(&self, note: XmlNote) {
        self.record(super::transaction::Event::Xml(note));
        self.merge_xml(note);
    }

    pub(super) fn merge_xml(&self, note: XmlNote) {
        let mut notes = self.xml_notes.borrow_mut();
        let held = notes
            .iter_mut()
            .find(|held| held.operation == note.operation && held.unread == note.unread);
        let Some(held) = held else {
            notes.push(note);
            return;
        };
        if let (Some(documents), Some(references)) = (
            held.documents.checked_add(note.documents),
            held.references.checked_add(note.references),
        ) {
            held.documents = documents;
            held.references = references;
        }
    }

    pub(super) fn take_xml_notes(&self) -> Vec<XmlNote> {
        std::mem::take(&mut self.xml_notes.borrow_mut())
    }

    pub(super) fn replay_charge(
        &self,
        dimension: ResourceDimension,
        amount: u64,
        operation: &'static str,
    ) -> Result<(), CodecError> {
        match dimension {
            ResourceDimension::InputBytes => self.charge_for(Charge::Input, amount, operation),
            ResourceDimension::DecompressedBytes => {
                self.charge_for(Charge::Decompressed, amount, operation)
            }
            ResourceDimension::RetainedBytes => {
                self.retain_bytes(amount, operation).map_err(Into::into)
            }
            ResourceDimension::Entities => self.charge_for(Charge::Entities, amount, operation),
            ResourceDimension::RecursionDepth => self
                .charge(
                    dimension,
                    &self.recursion_depth,
                    self.policy.limits.max_recursion_depth,
                    amount,
                    operation,
                )
                .map_err(Into::into),
        }
    }

    pub(super) fn leave(&self) {
        if let Some(depth) = self.recursion_depth.get().checked_sub(1) {
            self.recursion_depth.set(depth);
        }
    }

    pub(super) fn policy(&self) -> &DecodePolicy {
        &self.policy
    }

    pub(super) fn new(policy: DecodePolicy, input_bytes: u64) -> Self {
        let budget = Self {
            policy,
            input_bytes: Cell::new(0),
            decompressed: Cell::new(0),
            retained: Cell::new(0),
            entities: Cell::new(0),
            recursion_depth: Cell::new(0),
            fuse: Cell::new(None),
            xml_notes: RefCell::new(Vec::new()),
            trace: super::transaction::Trace::default(),
            decompression_allowance: Cell::new(0),
            retained_allowance: Cell::new(0),
            fork: None,
        };
        budget.set_input_bytes(input_bytes);
        budget
    }

    fn set_input_bytes(&self, input_bytes: u64) {
        self.input_bytes.set(input_bytes);
        self.decompression_allowance
            .set(self.proportional_allowance(
                self.policy.limits.max_decompressed_bytes_total,
                DECOMPRESSED_TOTAL_BASE,
                DECOMPRESSED_TOTAL_PER_INPUT_BYTE,
            ));
        self.retained_allowance.set(self.proportional_allowance(
            self.policy.limits.max_retained_bytes,
            RETAINED_BASE,
            RETAINED_PER_INPUT_BYTE,
        ));
    }

    pub(super) fn pooled(&self) -> [u64; 3] {
        [
            self.decompressed.get(),
            self.retained.get(),
            self.entities.get(),
        ]
    }

    pub(super) fn headroom(&self) -> [u64; 3] {
        let [decompressed, retained, entities] = self.pooled();
        [
            (
                self.policy.limits.max_decompressed_bytes_total,
                decompressed,
            ),
            (self.retained_allowance(), retained),
            (self.policy.limits.max_entities, entities),
        ]
        .map(|(limit, used)| {
            let Some(left) = limit.checked_sub(used) else {
                return 0;
            };
            left
        })
    }

    fn draw(&self, dimension: ResourceDimension, amount: u64) -> Result<(), ResourceLimit> {
        match &self.fork {
            Some(fork) if !fork.draw(dimension, amount) => {
                Err(self.refuse_resource(ForkAccount::refusal(dimension, amount)))
            }
            _ => Ok(()),
        }
    }

    pub(super) fn draw_growth(&self, before: [u64; 3], after: [u64; 3]) -> bool {
        POOLED
            .into_iter()
            .zip(before.into_iter().zip(after))
            .all(|(dimension, (before, after))| {
                after
                    .checked_sub(before)
                    .is_some_and(|growth| self.draw(dimension, growth).is_ok())
            })
    }

    pub(super) fn abandon_fork_if(
        &self,
        held: impl FnOnce(&ForkAccount) -> bool,
        operation: &'static str,
    ) -> Option<ResourceLimit> {
        let fork = self.fork.as_ref().filter(|fork| held(fork))?;
        fork.abandon();
        let mut refusal = ForkAccount::refusal(ResourceDimension::InputBytes, 0);
        refusal.operation = operation;
        Some(self.refuse_resource(refusal))
    }

    pub(super) fn fused(&self) -> Option<ResourceLimit> {
        self.fuse.get()
    }

    pub(super) fn proportional_allowance(
        &self,
        ceiling: u64,
        base: u64,
        per_input_byte: u64,
    ) -> u64 {
        super::policy::proportional_allowance(ceiling, base, per_input_byte, self.input_bytes.get())
    }

    pub(super) fn decompression_allowance(&self) -> u64 {
        self.decompression_allowance.get()
    }

    fn retained_allowance(&self) -> u64 {
        self.retained_allowance.get()
    }

    pub(super) fn input_bytes(&self) -> u64 {
        self.input_bytes.get()
    }

    pub(super) fn charge_for(
        &self,
        kind: Charge,
        amount: u64,
        operation: &'static str,
    ) -> Result<(), CodecError> {
        let (dimension, used, limit) = match kind {
            Charge::Input => (
                ResourceDimension::InputBytes,
                &self.input_bytes,
                self.policy.limits.max_input_bytes,
            ),
            Charge::Decompressed => (
                ResourceDimension::DecompressedBytes,
                &self.decompressed,
                self.decompression_allowance(),
            ),
            Charge::Expanded => (
                ResourceDimension::DecompressedBytes,
                &self.decompressed,
                self.policy.limits.max_decompressed_bytes_total,
            ),
            Charge::Entities => (
                ResourceDimension::Entities,
                &self.entities,
                self.policy.limits.max_entities,
            ),
        };
        let charged = self.charge(dimension, used, limit, amount, operation);
        if matches!(kind, Charge::Input) {
            self.set_input_bytes(self.input_bytes.get());
        }
        charged.map_err(Into::into)
    }

    pub(super) fn decompressed_used(&self) -> u64 {
        self.decompressed.get()
    }

    fn charge(
        &self,
        dimension: ResourceDimension,
        used: &Cell<u64>,
        limit: u64,
        amount: u64,
        operation: &'static str,
    ) -> Result<(), ResourceLimit> {
        self.record(super::transaction::Event::Charge(
            dimension, amount, operation,
        ));
        if let Some(resource) = self.fuse.get() {
            return Err(resource);
        }
        let before = used.get();
        #[cfg(feature = "test-support")]
        let limit = super::test_support::charge_limit(
            &self.policy.limits,
            dimension,
            operation,
            before,
            amount,
        )
        .map_or(limit, |probe| limit.min(probe));
        let Some(next) = before.checked_add(amount).filter(|&next| next <= limit) else {
            return Err(self.refuse_limit(
                dimension,
                ResourceFailure::BudgetExceeded,
                limit,
                before,
                amount,
                operation,
            ));
        };
        self.draw(dimension, amount)?;
        used.set(next);
        #[cfg(feature = "test-support")]
        super::test_support::record_charge(dimension, operation, amount);
        Ok(())
    }

    pub(super) fn refuse_limit(
        &self,
        dimension: ResourceDimension,
        reason: ResourceFailure,
        limit: u64,
        used: u64,
        additional: u64,
        operation: &'static str,
    ) -> ResourceLimit {
        self.refuse_resource(ResourceLimit::new(
            dimension, reason, limit, used, additional, operation,
        ))
    }

    pub(super) fn refuse_resource(&self, resource: ResourceLimit) -> ResourceLimit {
        self.fuse.set(Some(resource));
        resource
    }

    pub(super) fn recover_part(&self, expected: ResourceLimit) -> Result<(), ResourceLimit> {
        match self.fuse.get() {
            Some(actual) if actual == expected && actual.scope == LimitScope::Part => {
                self.fuse.set(None);
                Ok(())
            }
            Some(actual) => Err(actual),
            None => Ok(()),
        }
    }

    pub(super) fn refuse(
        &self,
        dimension: ResourceDimension,
        reason: ResourceFailure,
        limit: u64,
        used: u64,
        additional: u64,
        operation: &'static str,
    ) -> CodecError {
        self.refuse_limit(dimension, reason, limit, used, additional, operation)
            .into()
    }

    pub(super) fn retain_bytes(
        &self,
        bytes: u64,
        operation: &'static str,
    ) -> Result<(), ResourceLimit> {
        self.charge(
            ResourceDimension::RetainedBytes,
            &self.retained,
            self.retained_allowance(),
            bytes,
            operation,
        )
    }

    pub(super) fn retained_bytes_available(&self) -> u64 {
        let available = self.retained_available();
        self.record(super::transaction::Event::Available(available));
        available
    }

    pub(super) fn retained_available(&self) -> u64 {
        if self.fuse.get().is_some() {
            0
        } else {
            let Some(available) = self.retained_allowance().checked_sub(self.retained.get()) else {
                return 0;
            };
            available
        }
    }

    pub(super) fn retained_allocation_failed(
        &self,
        requested: u64,
        operation: &'static str,
    ) -> CodecError {
        self.refuse_limit(
            ResourceDimension::RetainedBytes,
            ResourceFailure::AllocationFailed,
            self.retained_allowance(),
            self.retained.get(),
            requested,
            operation,
        )
        .into()
    }

    pub(super) fn admit_optional(
        &self,
        bytes: u64,
        entities: u64,
        operation: &'static str,
    ) -> Result<(), ResourceLimit> {
        if let Some(limit) = self.fused() {
            return Err(limit);
        }
        let retained = self.retained.get();
        let entity_count = self.entities.get();
        let retained_limit = self.retained_allowance();
        let entities_limit = self.policy.limits.max_entities;
        let next = match (
            retained.checked_add(bytes),
            entity_count.checked_add(entities),
        ) {
            (Some(r), Some(e)) if r <= retained_limit && e <= entities_limit => Ok((r, e)),
            (r, _) if r.is_none_or(|total| total > retained_limit) => Err(ResourceLimit {
                scope: LimitScope::Part,
                dimension: ResourceDimension::RetainedBytes,
                reason: ResourceFailure::BudgetExceeded,
                limit: retained_limit,
                used: retained,
                additional: bytes,
                operation,
            }),
            _ => Err(ResourceLimit {
                scope: LimitScope::Part,
                dimension: ResourceDimension::Entities,
                reason: ResourceFailure::BudgetExceeded,
                limit: entities_limit,
                used: entity_count,
                additional: entities,
                operation,
            }),
        };
        self.record(super::transaction::Event::OptionalOutput {
            bytes,
            entities,
            operation,
            refusal: next.err(),
        });
        let (next_retained, next_entities) = next?;
        self.draw(ResourceDimension::RetainedBytes, bytes)?;
        self.draw(ResourceDimension::Entities, entities)?;
        self.retained.set(next_retained);
        self.entities.set(next_entities);
        Ok(())
    }

    pub(super) fn nesting_headroom(&self) -> u64 {
        if self.fuse.get().is_some() {
            return 0;
        }
        let Some(headroom) = self
            .policy
            .limits
            .max_recursion_depth
            .checked_sub(self.recursion_depth.get())
        else {
            return 0;
        };
        headroom
    }

    pub(super) fn enter_nested(
        &self,
        operation: &'static str,
    ) -> Result<DepthGuard<'_>, ResourceLimit> {
        self.charge(
            ResourceDimension::RecursionDepth,
            &self.recursion_depth,
            self.policy.limits.max_recursion_depth,
            1,
            operation,
        )?;
        Ok(DepthGuard { budget: self })
    }
}

/// A guard holding one unit of recursive nesting depth.
#[derive(Debug)]
pub struct DepthGuard<'a> {
    budget: &'a DecodeBudget,
}

impl Drop for DepthGuard<'_> {
    fn drop(&mut self) {
        let Some(depth) = self.budget.recursion_depth.get().checked_sub(1) else {
            return;
        };
        self.budget.record(super::transaction::Event::Leave);
        self.budget.recursion_depth.set(depth);
    }
}

/// A local work counter for one bounded search or iteration.
///
/// Exhaustion is sticky: once a charge is refused, every later charge is
/// refused. A caller that runs out skips the step it bounds and reports the
/// skip; exhaustion never refuses the decode session.
#[derive(Debug)]
pub struct WorkBudget {
    limit: usize,
    account: Rc<WorkAccount>,
    recursion_depth: Cell<usize>,
}

#[derive(Debug)]
struct WorkAccount {
    remaining: Cell<Option<usize>>,
    parent: Option<Rc<WorkAccount>>,
    pool: Option<PoolDraw>,
}

#[derive(Debug)]
pub(super) struct SharedPool {
    remaining: AtomicU64,
}

impl SharedPool {
    pub(super) fn new(limit: u64) -> Self {
        Self {
            remaining: AtomicU64::new(limit),
        }
    }

    pub(super) fn remaining(&self) -> u64 {
        self.remaining.load(Ordering::Relaxed)
    }

    pub(super) fn draw(&self, reserved: &Cell<u64>, amount: u64, workers: u64, chunk: u64) -> bool {
        let held = reserved.get();
        if let Some(left) = held.checked_sub(amount) {
            reserved.set(left);
            return true;
        }
        let need = amount.abs_diff(held);
        let mut current = self.remaining.load(Ordering::Relaxed);
        loop {
            let Some(spare) = current.checked_sub(need) else {
                return false;
            };
            let reserve = workers
                .checked_mul(2)
                .and_then(|divisor| spare.checked_div(divisor))
                .unwrap_or(0)
                .min(chunk);
            match self.remaining.compare_exchange_weak(
                current,
                spare.abs_diff(reserve),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    reserved.set(reserve);
                    return true;
                }
                Err(actual) => current = actual,
            }
        }
    }

    pub(super) fn refund(&self, amount: u64) {
        if amount > 0 {
            self.remaining.fetch_add(amount, Ordering::Relaxed);
        }
    }
}

/// Work units that counters on several threads share, so that their work
/// together stays within one limit. Each thread charges a counter of its
/// own drawn from the pool ([`WorkBudget::drawing_from`]).
#[derive(Debug)]
pub struct AtomicWorkPool {
    pool: SharedPool,
    workers: u64,
    limit: usize,
}

const WORK_CHUNK: u64 = 1 << 12;

impl AtomicWorkPool {
    /// A pool of `limit` units for counters on up to `workers` threads.
    #[must_use]
    pub fn new(limit: usize, workers: usize) -> Self {
        Self {
            pool: SharedPool::new(u64_from_index(limit)),
            workers: u64_from_index(workers.max(1)),
            limit,
        }
    }

    fn as_usize(&self, raw: u64) -> usize {
        let Ok(value) = usize::try_from(raw) else {
            debug_assert!(false, "AtomicWorkPool exceeded its usize limit");
            return self.limit;
        };
        value
    }

    /// The units that no counter has drawn.
    pub fn remaining(&self) -> usize {
        self.as_usize(self.pool.remaining())
    }
}

#[derive(Debug)]
struct PoolDraw {
    pool: Arc<AtomicWorkPool>,
    reserved: Cell<u64>,
}

impl PoolDraw {
    fn draw(&self, work: usize) -> bool {
        self.pool.pool.draw(
            &self.reserved,
            u64_from_index(work),
            self.pool.workers,
            WORK_CHUNK,
        )
    }

    fn available(&self) -> usize {
        let total = self
            .reserved
            .get()
            .checked_add(self.pool.pool.remaining())
            .unwrap_or(u64_from_index(self.pool.limit));
        self.pool.as_usize(total)
    }
}

impl Drop for PoolDraw {
    fn drop(&mut self) {
        self.pool.pool.refund(self.reserved.take());
    }
}

/// RAII guard for one recursive frame of a [`WorkBudget`].
#[derive(Debug)]
pub struct WorkBudgetRecursionGuard<'budget> {
    budget: &'budget WorkBudget,
}

impl Drop for WorkBudgetRecursionGuard<'_> {
    fn drop(&mut self) {
        if let Some(depth) = self.budget.recursion_depth.get().checked_sub(1) {
            self.budget.recursion_depth.set(depth);
        }
    }
}

impl WorkBudget {
    /// The recursion ceiling of [`WorkBudget::recursion_guard`].
    pub const RECURSION_DEPTH: usize = 256;

    /// Creates a work counter with `limit` units.
    #[must_use]
    pub fn new(limit: usize) -> Self {
        Self::with_parent(limit, None)
    }

    fn with_parent(limit: usize, parent: Option<Rc<WorkAccount>>) -> Self {
        Self::account(limit, parent, None)
    }

    fn account(limit: usize, parent: Option<Rc<WorkAccount>>, pool: Option<PoolDraw>) -> Self {
        Self {
            limit,
            account: Rc::new(WorkAccount {
                remaining: Cell::new(Some(limit)),
                parent,
                pool,
            }),
            recursion_depth: Cell::new(0),
        }
    }

    /// Creates a work counter of `limit` units whose every charge also
    /// draws from `pool`. A charge that the pool cannot pay exhausts this
    /// counter only. Work of counters on several threads drawn from one pool
    /// never exceeds the pool's limit in all.
    #[must_use]
    pub fn drawing_from(pool: &Arc<AtomicWorkPool>, limit: usize) -> Self {
        Self::account(
            limit,
            None,
            Some(PoolDraw {
                pool: Arc::clone(pool),
                reserved: Cell::new(0),
            }),
        )
    }

    fn ancestors(&self) -> impl Iterator<Item = &WorkAccount> {
        std::iter::successors(self.account.parent.as_deref(), |account| {
            account.parent.as_deref()
        })
    }

    fn chain(&self) -> impl Iterator<Item = &WorkAccount> {
        std::iter::once(&*self.account).chain(self.ancestors())
    }

    /// Charges one work unit, returning false after exhaustion.
    #[inline]
    pub fn charge(&self) -> bool {
        self.charge_by(1)
    }

    /// Charges several work units, with sticky exhaustion on refusal.
    ///
    /// A charging slice also charges every counter it was drawn from. A
    /// charge that one of them cannot pay exhausts this counter only.
    #[inline]
    pub fn charge_by(&self, work: usize) -> bool {
        let charged = self.debit(work);
        #[cfg(feature = "test-support")]
        if charged {
            super::test_support::record_work(work);
        }
        charged
    }

    /// Charges `work` units if this counter can pay them, and stays usable
    /// where it cannot.
    ///
    /// The refusal exhausts a counter that draws from a pool: what the other
    /// threads hold at that moment decides there, and the result of such a fork
    /// must not stand.
    pub fn charge_if_affordable(&self, work: usize) -> bool {
        if self.affords(work) {
            return self.charge_by(work);
        }
        for account in self.chain().filter(|account| account.pool.is_some()) {
            account.remaining.set(None);
        }
        false
    }

    #[inline]
    fn debit(&self, work: usize) -> bool {
        let Some(remaining) = self.account.remaining.get() else {
            return false;
        };
        if self.account.pool.is_none() {
            match &self.account.parent {
                None => {
                    let Some(left) = remaining.checked_sub(work) else {
                        self.exhaust();
                        return false;
                    };
                    self.account.remaining.set(Some(left));
                    return true;
                }
                Some(parent) if parent.parent.is_none() && parent.pool.is_none() => {
                    let Some(parent_rem) = parent.remaining.get() else {
                        self.exhaust();
                        return false;
                    };
                    let (Some(left), Some(parent_left)) =
                        (remaining.checked_sub(work), parent_rem.checked_sub(work))
                    else {
                        self.exhaust();
                        return false;
                    };
                    self.account.remaining.set(Some(left));
                    parent.remaining.set(Some(parent_left));
                    return true;
                }
                _ => {}
            }
        }
        self.debit_slow(work, remaining)
    }

    #[cold]
    #[inline(never)]
    fn debit_slow(&self, work: usize, remaining: usize) -> bool {
        let affordable = |account: &WorkAccount| {
            account
                .remaining
                .get()
                .is_some_and(|remaining| work <= remaining)
        };
        let drawn = || {
            self.chain()
                .find_map(|account| account.pool.as_ref())
                .is_none_or(|pool| pool.draw(work))
        };
        let Some(left) = remaining.checked_sub(work) else {
            self.exhaust();
            return false;
        };
        if !self.ancestors().all(affordable) || !drawn() {
            self.exhaust();
            return false;
        }
        self.account.remaining.set(Some(left));
        for account in self.ancestors() {
            account.remaining.set(
                account
                    .remaining
                    .get()
                    .and_then(|rem| rem.checked_sub(work)),
            );
        }
        true
    }

    /// Whether this counter, each counter it was drawn from and their pool can
    /// pay a charge of `work` units now. It charges nothing.
    pub(super) fn affords(&self, work: usize) -> bool {
        self.chain().all(|account| {
            account
                .remaining
                .get()
                .is_some_and(|remaining| work <= remaining)
                && account
                    .pool
                    .as_ref()
                    .is_none_or(|pool| work <= pool.available())
        })
    }

    /// Returns whether this counter has refused a charge.
    pub fn exhausted(&self) -> bool {
        self.account.remaining.get().is_none()
    }

    /// Marks this counter exhausted. The counters it was drawn from are not.
    pub fn exhaust(&self) {
        self.account.remaining.set(None);
    }

    /// Returns the work units a charge can still use: the smallest remainder
    /// of this counter, every counter it was drawn from, and the pool they
    /// draw on.
    pub fn remaining(&self) -> usize {
        self.chain()
            .map(|account| {
                let own = account.remaining.get().unwrap_or(0);
                account
                    .pool
                    .as_ref()
                    .map_or(own, |pool| own.min(pool.available()))
            })
            .min()
            .unwrap_or(0)
    }

    /// Returns work charged to this counter and the remainder forfeited by
    /// exhaustion.
    pub fn consumed(&self) -> usize {
        self.limit
            .abs_diff(self.account.remaining.get().unwrap_or(0))
    }

    /// Enters one recursive frame, refusing past [`WorkBudget::RECURSION_DEPTH`].
    /// The refusal exhausts the counter; it does not touch a decode session.
    pub fn recursion_guard(&self) -> Result<WorkBudgetRecursionGuard<'_>, BudgetExhausted> {
        let Some(next) = self
            .recursion_depth
            .get()
            .checked_add(1)
            .filter(|&next| next <= Self::RECURSION_DEPTH)
        else {
            self.exhaust();
            return Err(BudgetExhausted);
        };
        self.recursion_depth.set(next);
        Ok(WorkBudgetRecursionGuard { budget: self })
    }

    /// Creates a child counter capped by this counter's remainder.
    ///
    /// The child's charges do not reach this counter until
    /// [`WorkBudget::consume_child`] transfers them.
    #[must_use]
    pub fn child_slice(&self, limit: usize) -> WorkBudget {
        WorkBudget::new(limit.min(self.remaining()))
    }

    /// Creates a child counter of at most `limit` units whose every charge is
    /// also charged to this counter, so the work below a counter never
    /// exceeds its limit.
    ///
    /// Exhausting the child, by its own limit or by an ancestor that cannot
    /// pay, leaves this counter usable.
    #[must_use]
    pub fn charging_slice(&self, limit: usize) -> WorkBudget {
        WorkBudget::with_parent(limit.min(self.remaining()), Some(Rc::clone(&self.account)))
    }

    /// Charges this counter for work consumed by a child counter.
    ///
    /// # Errors
    ///
    /// [`BudgetExhausted`] when the child's work is above this counter's
    /// remainder. The counter marks itself exhausted in that case.
    pub fn consume_child(&self, child: &WorkBudget) -> Result<(), BudgetExhausted> {
        if self.debit(child.consumed()) {
            Ok(())
        } else {
            Err(BudgetExhausted)
        }
    }
}

/// A work budget reached its limit.
///
/// The budget marks itself exhausted when it refuses, so this error names the
/// event and carries no state of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("work budget exhausted")]
pub struct BudgetExhausted;

/// The work a step over `items` owes a [`WorkBudget`].
///
/// A step that walks no item still runs, so it owes one unit. Charging zero
/// would leave an unbounded number of empty steps free of the budget, and the
/// walk that makes them would not be bounded by it.
#[must_use]
pub const fn work_units(items: usize) -> usize {
    match items {
        0 => 1,
        items => items,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{work_units, AtomicWorkPool, Charge, DecodeBudget, WorkBudget, RETAINED_BASE};
    use crate::decode::{DecodePolicy, ResourceDimension, ResourceFailure};

    fn descend(budget: &WorkBudget, depth: usize) -> usize {
        let Ok(_guard) = budget.recursion_guard() else {
            return depth;
        };
        descend(budget, depth + 1)
    }

    #[test]
    fn recursion_guard_is_bounded_and_exhausts_the_counter() {
        let budget = WorkBudget::new(10_000);
        assert_eq!(descend(&budget, 0), WorkBudget::RECURSION_DEPTH);
        assert!(budget.exhausted());
    }

    #[test]
    fn a_step_over_no_item_owes_exactly_one_unit() {
        assert_eq!(work_units(0), 1);
        for items in [1, 2, 7, usize::MAX] {
            assert_eq!(work_units(items), items);
        }

        let budget = WorkBudget::new(1);
        assert!(budget.charge_by(work_units(0)));
        assert_eq!(budget.consumed(), 1);
        assert!(!budget.charge_by(work_units(0)));
        assert!(budget.exhausted());
    }

    #[test]
    fn child_consumption_transfers_to_the_parent_once() {
        let parent = WorkBudget::new(3);
        let child = parent.child_slice(2);
        assert!(child.charge());
        assert!(parent.consume_child(&child).is_ok());
        assert_eq!(parent.remaining(), 2);
        let greedy = WorkBudget::new(5);
        assert!(greedy.charge_by(5));
        assert!(parent.consume_child(&greedy).is_err());
        assert!(parent.exhausted());
    }

    #[test]
    fn charging_slices_charge_every_ancestor_and_exhaust_locally() {
        let root = WorkBudget::new(10);
        let child = root.charging_slice(8);
        let grandchild = child.charging_slice(100);
        assert_eq!(grandchild.remaining(), 8);
        assert!(grandchild.charge_by(3));
        assert_eq!((root.remaining(), child.remaining()), (7, 5));
        assert_eq!(grandchild.consumed(), 3);

        assert!(root.charge_by(5));
        assert_eq!(grandchild.remaining(), 2);
        assert!(!grandchild.charge_by(3));
        assert!(grandchild.exhausted());
        assert!(!child.exhausted() && !root.exhausted());
        assert_eq!((root.remaining(), child.remaining()), (2, 2));

        let sibling = child.charging_slice(1);
        assert!(sibling.charge());
        assert!(!sibling.charge());
        assert!(!child.exhausted());
        assert_eq!(root.remaining(), 1);

        root.exhaust();
        assert!(!child.charge());
        assert!(child.exhausted());
        assert_eq!(root.consumed(), 10);
    }

    #[test]
    fn counters_on_several_threads_use_exactly_the_pool_in_all() {
        let pool = Arc::new(AtomicWorkPool::new(100_003, 8));
        let charged: usize = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    let pool = &pool;
                    scope.spawn(move || {
                        let budget = WorkBudget::drawing_from(pool, usize::MAX);
                        let mut charged = 0;
                        while budget.charge() {
                            charged += 1;
                        }
                        charged
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .sum()
        });
        assert_eq!(charged, 100_003);
        assert_eq!(pool.remaining(), 0);
    }

    #[test]
    fn a_pool_counter_keeps_its_own_limit_and_returns_its_reserve() {
        let pool = Arc::new(AtomicWorkPool::new(100, 1));
        {
            let budget = WorkBudget::drawing_from(&pool, 5);
            assert!(budget.charge_by(5));
            assert!(!budget.charge());
            assert!(budget.exhausted());
            assert_eq!(budget.consumed(), 5);
        }
        assert_eq!(pool.remaining(), 95);
        let budget = WorkBudget::drawing_from(&pool, usize::MAX);
        let slice = budget.charging_slice(1000);
        assert_eq!(slice.remaining(), 95);
        assert!(slice.charge_by(95));
        assert!(!slice.charge());
        assert!(!budget.exhausted());
        assert!(!budget.charge());
        assert_eq!(pool.remaining(), 0);
    }

    #[test]
    fn a_refusal_that_another_thread_can_cause_exhausts_the_counter() {
        let own = WorkBudget::new(10);
        assert!(!own.charge_if_affordable(11) && !own.exhausted());
        assert!(own.charge_if_affordable(10));

        let pool = Arc::new(AtomicWorkPool::new(10, 1));
        let other = WorkBudget::drawing_from(&pool, 10);
        assert!(other.charge_if_affordable(6));
        let fork = WorkBudget::drawing_from(&pool, 10);
        assert!(!fork.charging_slice(5).charge_if_affordable(5));
        assert!(fork.exhausted() && !other.exhausted());
    }

    #[test]
    fn pooled_work_committed_in_order_matches_the_items_run_in_order() {
        let costs: Vec<usize> = (0..40).map(|item| item * 7 % 13 + 1).collect();
        let run = |budget: &WorkBudget, cost: usize| (0..cost).all(|_| budget.charge());
        for limit in [0, 1, 50, 150, 260, 1000] {
            let serial = WorkBudget::new(limit);
            let expected: Vec<bool> = costs.iter().map(|&cost| run(&serial, cost)).collect();
            let pool = Arc::new(AtomicWorkPool::new(limit, 4));
            let forked: Vec<Option<usize>> = std::thread::scope(|scope| {
                let handles: Vec<_> = costs
                    .chunks(10)
                    .map(|chunk| {
                        let pool = &pool;
                        scope.spawn(move || {
                            chunk
                                .iter()
                                .map(|&cost| {
                                    let budget = WorkBudget::drawing_from(pool, limit);
                                    run(&budget, cost).then(|| budget.consumed())
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .flat_map(|handle| handle.join().unwrap())
                    .collect()
            });
            let session = WorkBudget::new(limit);
            let mut results = Vec::new();
            for consumed in forked {
                match consumed {
                    Some(consumed) if session.remaining() >= consumed => {
                        assert!(session.charge_by(consumed));
                        results.push(true);
                    }
                    _ => break,
                }
            }
            while let Some(&cost) = costs.get(results.len()) {
                results.push(run(&session, cost));
            }
            assert_eq!(results, expected, "limit {limit}");
            assert_eq!(session.remaining(), serial.remaining(), "limit {limit}");
        }
    }

    #[test]
    fn retained_allocation_refusal_fuses_with_current_usage() {
        let session = DecodeBudget::new(DecodePolicy::default(), 1);
        session
            .retain_bytes(3, "copy retained")
            .expect("retained charge fits the default session allowance");
        let crate::CodecError::ResourceLimit(limit) =
            session.retained_allocation_failed(5, "copy retained")
        else {
            panic!("retained allocation must produce a resource refusal");
        };
        assert_eq!(limit.dimension, ResourceDimension::RetainedBytes);
        assert_eq!(limit.reason, ResourceFailure::AllocationFailed);
        assert_eq!(limit.used, 3);
        assert_eq!(limit.additional, 5);
        assert_eq!(session.fused(), Some(limit));
    }

    #[test]
    fn retained_bytes_available_is_zero_after_any_dimension_fuses() {
        let mut policy = DecodePolicy::default();
        policy.limits.max_retained_bytes = RETAINED_BASE / 2;
        let retained_session = DecodeBudget::new(policy, 3);
        assert!(retained_session
            .retain_bytes(policy.limits.max_retained_bytes + 1, "retain over limit")
            .is_err());
        assert!(retained_session.fused().is_some());
        assert_eq!(retained_session.retained_bytes_available(), 0);

        let entity_session = DecodeBudget::new(policy, 3);
        assert!(entity_session
            .charge_for(
                Charge::Entities,
                policy.limits.max_entities + 1,
                "entities over limit"
            )
            .is_err());
        assert!(entity_session.fused().is_some());
        assert_eq!(entity_session.retained_bytes_available(), 0);
    }

    #[test]
    fn zero_charge_refuses_when_usage_already_exceeds_limit() {
        let mut policy = DecodePolicy::default();
        policy.limits.max_entities = 1;
        let session = DecodeBudget::new(policy, 1);
        session.entities.set(2);
        let error = session.charge_for(Charge::Entities, 0, "entities");
        assert!(matches!(
            error,
            Err(crate::CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.reason == ResourceFailure::BudgetExceeded
                    && limit.used == 2
                    && limit.additional == 0
        ));
    }

    #[test]
    fn shared_pool_draw_handles_extreme_worker_counts_without_overflow() {
        let pool = super::SharedPool::new(100);
        let reserved = std::cell::Cell::new(0);
        assert!(pool.draw(&reserved, 10, u64::MAX, 64));
        assert_eq!(reserved.get(), 0);
        assert_eq!(pool.remaining(), 90);
        assert!(pool.draw(&reserved, 10, 0, 64));
        assert_eq!(reserved.get(), 0);
        assert_eq!(pool.remaining(), 80);
    }
}
