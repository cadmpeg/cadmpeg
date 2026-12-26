// SPDX-License-Identifier: Apache-2.0
//! Physical memory accounting for archive buffers, decoded records, subtype
//! indexes, and planner state.
//!
//! A [`MemoryLedger`] is a shared byte budget. Optional work reserves bytes
//! with [`MemoryLedger::try_reserve`], which never blocks and refuses once the
//! budget would be exceeded; mandatory work that has no fallback reserves with
//! [`MemoryLedger::reserve_mandatory`], which always succeeds and may exceed
//! the budget, after which [`MemoryLedger::soft_exceeded`] reports the breach.
//! Every reservation is an RAII [`MemoryReservation`] that gives its bytes
//! back when dropped. The ledger tracks physical residency only; it never
//! changes logical `DecodeContext` admission.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Who may authorize memory beyond the soft budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExecutionAuthority {
    /// The single coordinating thread. Only it enters the mandatory
    /// single-record materialization floor or serial oversized execution.
    GlobalCoordinator,
    /// A speculative worker. A denied reservation propagates to the enclosing
    /// coordinator, which replays the work.
    SpeculativeWorker,
}

#[derive(Debug)]
struct LedgerState {
    budget: u64,
    live: AtomicU64,
}

/// Shared physical byte budget. Clones share one budget.
#[derive(Clone, Debug)]
pub struct MemoryLedger {
    state: Arc<LedgerState>,
}

impl MemoryLedger {
    /// A ledger that refuses optional reservations beyond `bytes`.
    #[must_use]
    pub fn with_budget(bytes: u64) -> Self {
        Self {
            state: Arc::new(LedgerState {
                budget: bytes,
                live: AtomicU64::new(0),
            }),
        }
    }

    /// A ledger that admits every reservation and still counts live bytes.
    #[must_use]
    pub fn unlimited() -> Self {
        Self::with_budget(u64::MAX)
    }

    /// Reserve `bytes` when the budget holds them; never blocks.
    #[must_use]
    pub fn try_reserve(&self, bytes: u64) -> Option<MemoryReservation> {
        self.try_grow(bytes).then(|| MemoryReservation {
            ledger: self.clone(),
            bytes,
        })
    }

    /// Reserve `bytes` for work that has no fallback. The reservation always
    /// succeeds; it may leave the ledger above its budget.
    #[must_use]
    pub fn reserve_mandatory(&self, bytes: u64) -> MemoryReservation {
        self.grow(bytes);
        MemoryReservation {
            ledger: self.clone(),
            bytes,
        }
    }

    /// Bytes that live reservations hold.
    #[must_use]
    pub fn live_bytes(&self) -> u64 {
        self.state.live.load(Ordering::Acquire)
    }

    /// The soft budget in bytes.
    #[must_use]
    pub fn budget_bytes(&self) -> u64 {
        self.state.budget
    }

    /// Whether mandatory reservations hold the ledger above its budget.
    #[must_use]
    pub fn soft_exceeded(&self) -> bool {
        self.live_bytes() > self.state.budget
    }

    /// Whether both handles share one budget.
    #[must_use]
    pub fn same_ledger(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }

    fn try_grow(&self, bytes: u64) -> bool {
        let budget = self.state.budget;
        let mut live = self.state.live.load(Ordering::Acquire);
        loop {
            let Some(next) = live.checked_add(bytes).filter(|&next| next <= budget) else {
                return false;
            };
            match self.state.live.compare_exchange_weak(
                live,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(actual) => live = actual,
            }
        }
    }

    fn grow(&self, bytes: u64) {
        let mut live = self.state.live.load(Ordering::Acquire);
        loop {
            let Some(next) = live.checked_add(bytes) else {
                return;
            };
            match self.state.live.compare_exchange_weak(
                live,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return,
                Err(actual) => live = actual,
            }
        }
    }

    fn release(&self, bytes: u64) {
        let mut live = self.state.live.load(Ordering::Acquire);
        loop {
            let Some(next) = live.checked_sub(bytes) else {
                return;
            };
            match self.state.live.compare_exchange_weak(
                live,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return,
                Err(actual) => live = actual,
            }
        }
    }
}

/// Bytes held in a [`MemoryLedger`] until this guard drops.
#[derive(Debug)]
pub struct MemoryReservation {
    ledger: MemoryLedger,
    bytes: u64,
}

impl MemoryReservation {
    /// An empty reservation on `ledger`, grown later with [`Self::resize`].
    #[must_use]
    pub fn empty(ledger: &MemoryLedger) -> Self {
        Self {
            ledger: ledger.clone(),
            bytes: 0,
        }
    }

    /// Bytes the reservation holds.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// The ledger the reservation draws from.
    #[must_use]
    pub fn ledger(&self) -> &MemoryLedger {
        &self.ledger
    }

    /// Resize the reservation to `bytes`. Shrinking always succeeds; growing
    /// succeeds only when the budget holds the growth, and leaves the
    /// reservation unchanged otherwise.
    pub fn resize(&mut self, bytes: u64) -> bool {
        if bytes <= self.bytes {
            self.shrink(bytes);
            return true;
        }
        let growth = bytes - self.bytes;
        if !self.ledger.try_grow(growth) {
            return false;
        }
        self.bytes = bytes;
        true
    }

    /// Resize the reservation to `bytes`, growing past the budget if needed.
    pub fn resize_mandatory(&mut self, bytes: u64) {
        if bytes <= self.bytes {
            self.shrink(bytes);
        } else {
            self.ledger.grow(bytes - self.bytes);
            self.bytes = bytes;
        }
    }

    /// Give back every byte above `bytes`.
    pub fn shrink(&mut self, bytes: u64) {
        if bytes < self.bytes {
            self.ledger.release(self.bytes - bytes);
            self.bytes = bytes;
        }
    }

    /// Move `bytes` of this reservation into a new reservation, or `None`
    /// when this reservation holds fewer bytes.
    #[must_use]
    pub fn split(&mut self, bytes: u64) -> Option<Self> {
        self.bytes = self.bytes.checked_sub(bytes)?;
        Some(Self {
            ledger: self.ledger.clone(),
            bytes,
        })
    }

    /// Merge `other` into this reservation when both draw from one ledger;
    /// otherwise return `other` unchanged.
    pub fn merge(&mut self, mut other: Self) -> Result<(), Self> {
        if !self.ledger.same_ledger(&other.ledger) {
            return Err(other);
        }
        let Some(merged) = self.bytes.checked_add(other.bytes) else {
            return Err(other);
        };
        other.bytes = 0;
        self.bytes = merged;
        Ok(())
    }
}

impl Drop for MemoryReservation {
    fn drop(&mut self) {
        if self.bytes != 0 {
            self.ledger.release(self.bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MemoryLedger;

    #[test]
    fn try_reserve_enforces_budget_limit_and_overflow() {
        let ledger = MemoryLedger::with_budget(10);
        let first = ledger.try_reserve(6).unwrap();
        assert_eq!(ledger.live_bytes(), 6);
        assert!(ledger.try_reserve(5).is_none());
        assert_eq!(ledger.live_bytes(), 6);
        let exact = ledger.try_reserve(4).unwrap();
        assert_eq!(ledger.live_bytes(), 10);
        assert!(ledger.try_reserve(1).is_none());
        assert!(ledger.try_reserve(u64::MAX).is_none());
        assert_eq!(ledger.live_bytes(), 10);
        drop(exact);
        drop(first);
        assert_eq!(ledger.live_bytes(), 0);

        let unlimited = MemoryLedger::unlimited();
        let held = unlimited.try_reserve(u64::MAX - 1).unwrap();
        assert_eq!(unlimited.live_bytes(), u64::MAX - 1);
        assert!(unlimited.try_reserve(2).is_none());
        assert_eq!(unlimited.live_bytes(), u64::MAX - 1);
        let last = unlimited.try_reserve(1).unwrap();
        assert_eq!(unlimited.live_bytes(), u64::MAX);
        assert!(unlimited.try_reserve(1).is_none());
        drop(last);
        drop(held);
        assert_eq!(unlimited.live_bytes(), 0);
    }
}
