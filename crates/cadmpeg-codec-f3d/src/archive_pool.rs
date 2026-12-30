// SPDX-License-Identifier: Apache-2.0
//! Two-tier byte-backed history archive pool backed by [`MemoryLedger`].
//!
//! Tier 1 caches uncompressed raw stream byte buffers (standalone `.smbh`
//! archives and `.f3z` member history entries) and evicts inactive buffers
//! individually under budget. Tier 2 caches parsed [`RawSabArchive`] metadata,
//! evicts inactive archives to compact [`EvictedArchiveReceipt`]s while
//! preserving each stream's [`ArchiveKey`], and rebuilds them on demand with
//! zero charges against the caller's [`DecodeContext`].
//!
//! Header discovery (keyed by [`HistoryHeaderKey`]) is maintained independently of
//! [`RawSabArchive`] outcomes so boundary-`0` and `history_boundary` scans
//! keep their independent failure semantics.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::RefCell;
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use cadmpeg_asm::history::{
    ArchiveKey, ArchiveLease, ArchiveOutcome, ExecutionAuthority, MaterializeError, MemoryLedger,
    MemoryReservation, RawSabArchive, RevisionMeta,
};
use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_asm::nurbs::toks::SubtypeTable;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::archive::EvictedArchiveReceipt;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::framing::{
    HistoryFraming, HistoryHeaderIndex, HistoryHeaderKey,
};

/// Default soft memory budget for one [`HistoryArchivePool`].
pub(crate) const DEFAULT_POOL_BUDGET_BYTES: u64 = 768 << 20;

// resource-cap: MAX_UNPINNED_TIER1_BYTES = N
pub(crate) const MAX_UNPINNED_TIER1_BYTES: u64 = 64 << 20;

/// Logical identifier for one uncompressed history byte buffer.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RawBufferKey {
    /// Empty for standalone documents; member archive path for `.f3z` members.
    pub(crate) scope: String,
    /// Entry path inside the container.
    pub(crate) entry: String,
}

impl RawBufferKey {
    pub(crate) fn new(scope: impl Into<String>, entry: impl Into<String>) -> Self {
        Self {
            scope: scope.into(),
            entry: entry.into(),
        }
    }
}

/// Logical identifier for one parsed [`RawSabArchive`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ArchiveIdentity {
    pub(crate) raw: RawBufferKey,
    pub(crate) width: RefWidth,
    pub(crate) history_boundary: usize,
}

/// Snapshot of pool residency and eviction counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PoolStats {
    pub(crate) resident_raw_buffers: usize,
    pub(crate) resident_archives: usize,
    pub(crate) evicted_archives: usize,
    pub(crate) tier1_evictions: u64,
    pub(crate) tier2_evictions: u64,
    pub(crate) tier2_rebuilds: u64,
    pub(crate) archive_hits: u64,
    pub(crate) raw_hits: u64,
    pub(crate) ledger_live_bytes: u64,
}

#[derive(Default)]
struct DroppedEntries {
    raw: Vec<Arc<[u8]>>,
    archives: Vec<Arc<RawSabArchive>>,
}

struct PoolCounters {
    clock: AtomicU64,
    tier1_evictions: AtomicU64,
    tier2_evictions: AtomicU64,
    tier2_rebuilds: AtomicU64,
    archive_hits: AtomicU64,
    raw_hits: AtomicU64,
    resident_tier1_bytes: AtomicU64,
    pinned_tier1_bytes: AtomicU64,
    resident_tier2_bytes: AtomicU64,
    pinned_tier2_bytes: AtomicU64,
}

impl PoolCounters {
    fn new() -> Self {
        Self {
            clock: AtomicU64::new(0),
            tier1_evictions: AtomicU64::new(0),
            tier2_evictions: AtomicU64::new(0),
            tier2_rebuilds: AtomicU64::new(0),
            archive_hits: AtomicU64::new(0),
            raw_hits: AtomicU64::new(0),
            resident_tier1_bytes: AtomicU64::new(0),
            pinned_tier1_bytes: AtomicU64::new(0),
            resident_tier2_bytes: AtomicU64::new(0),
            pinned_tier2_bytes: AtomicU64::new(0),
        }
    }

    fn tick(&self) -> u64 {
        match self
            .clock
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |c| c.checked_add(1))
        {
            Ok(prev) => prev.checked_add(1).unwrap_or(prev),
            Err(current) => current,
        }
    }

    fn inc(counter: &AtomicU64) {
        match counter.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1)) {
            Ok(_) | Err(_) => {}
        }
    }

    fn add_resident_tier1(&self, bytes: u64) {
        self.resident_tier1_bytes.fetch_add(bytes, Ordering::AcqRel);
    }

    fn sub_resident_tier1(&self, bytes: u64) {
        self.resident_tier1_bytes.fetch_sub(bytes, Ordering::AcqRel);
    }

    fn add_pinned_tier1(&self, bytes: u64) {
        self.pinned_tier1_bytes.fetch_add(bytes, Ordering::AcqRel);
    }

    fn sub_pinned_tier1(&self, bytes: u64) {
        self.pinned_tier1_bytes.fetch_sub(bytes, Ordering::AcqRel);
    }

    fn add_resident_tier2(&self, bytes: u64) {
        self.resident_tier2_bytes.fetch_add(bytes, Ordering::AcqRel);
    }

    fn sub_resident_tier2(&self, bytes: u64) {
        self.resident_tier2_bytes.fetch_sub(bytes, Ordering::AcqRel);
    }

    fn add_pinned_tier2(&self, bytes: u64) {
        self.pinned_tier2_bytes.fetch_add(bytes, Ordering::AcqRel);
    }

    fn sub_pinned_tier2(&self, bytes: u64) {
        self.pinned_tier2_bytes.fetch_sub(bytes, Ordering::AcqRel);
    }

    fn unpinned_tier1_bytes(&self) -> u64 {
        let resident = self.resident_tier1_bytes.load(Ordering::Acquire);
        let pinned = self.pinned_tier1_bytes.load(Ordering::Acquire);
        let mut unpinned = 0_u64;
        if let Some(diff) = resident.checked_sub(pinned) {
            unpinned = diff;
        }
        unpinned
    }

    fn unpinned_tier2_bytes(&self) -> u64 {
        let resident = self.resident_tier2_bytes.load(Ordering::Acquire);
        let pinned = self.pinned_tier2_bytes.load(Ordering::Acquire);
        let mut unpinned = 0_u64;
        if let Some(diff) = resident.checked_sub(pinned) {
            unpinned = diff;
        }
        unpinned
    }
}

struct RawBufferSlot {
    bytes: Option<Arc<[u8]>>,
    reservation: MemoryReservation,
    resident_bytes: u64,
    pins: AtomicUsize,
    last_used: AtomicU64,
    demoted: AtomicBool,
}

enum ArchiveState {
    /// Placeholder created before the first build finishes.
    Empty,
    Resident {
        archive: Arc<RawSabArchive>,
        _reservation: MemoryReservation,
        resident_bytes: u64,
        pins: AtomicUsize,
        last_used: AtomicU64,
    },
    Evicted {
        receipt: EvictedArchiveReceipt,
    },
    Rejected,
}

struct ArchiveSlot {
    identity: ArchiveIdentity,
    state: ArchiveState,
}

struct PoolInner {
    next_key: u64,
    identities: FastMap<ArchiveIdentity, ArchiveKey>,
    raw_buffers: FastMap<RawBufferKey, RawBufferSlot>,
    archives: FastMap<ArchiveKey, ArchiveSlot>,
    headers: FastMap<HistoryHeaderKey, Option<HistoryHeaderIndex>>,
    full_framings: FastMap<RawBufferKey, HistoryFraming>,
}

impl PoolInner {
    fn new() -> Self {
        Self {
            next_key: 1,
            identities: FastMap::default(),
            raw_buffers: FastMap::default(),
            archives: FastMap::default(),
            headers: FastMap::default(),
            full_framings: FastMap::default(),
        }
    }

    fn key_for(&mut self, identity: &ArchiveIdentity) -> ArchiveKey {
        if let Some(&key) = self.identities.get(identity) {
            return key;
        }
        let key = ArchiveKey::new(self.next_key);
        if let Some(next) = self.next_key.checked_add(1) {
            self.next_key = next;
        }
        self.identities.insert(identity.clone(), key);
        self.archives.insert(
            key,
            ArchiveSlot {
                identity: identity.clone(),
                state: ArchiveState::Empty,
            },
        );
        key
    }

    /// Evict inactive Tier-1 raw byte buffers, then inactive Tier-2
    /// [`RawSabArchive`] entries (converting them to [`EvictedArchiveReceipt`])
    /// until `needed` bytes fit in `ledger` or nothing unpinned remains.
    ///
    /// Evicted `Arc` payloads are returned in [`DroppedEntries`] so the caller
    /// releases them after dropping the pool lock.
    fn evict_for(
        &mut self,
        ledger: &MemoryLedger,
        counters: &PoolCounters,
        needed: u64,
        exclude_raw: Option<&RawBufferKey>,
        exclude_archive: Option<ArchiveKey>,
    ) -> (DroppedEntries, u64) {
        let mut dropped = DroppedEntries::default();
        let mut freed = 0_u64;
        let budget = ledger.budget_bytes();
        if ledger
            .live_bytes()
            .checked_add(needed)
            .is_some_and(|total| total <= budget)
        {
            return (dropped, freed);
        }

        // Tier 1: evict inactive raw byte buffers (demoted first, then LRU).
        let mut tier1_victims: Vec<(bool, u64, RawBufferKey)> = self
            .raw_buffers
            .iter()
            .filter(|(k, slot)| {
                slot.bytes.is_some()
                    && slot.pins.load(Ordering::Acquire) == 0
                    && exclude_raw.is_none_or(|ex| ex != *k)
            })
            .map(|(k, slot)| {
                (
                    !slot.demoted.load(Ordering::Acquire),
                    slot.last_used.load(Ordering::Acquire),
                    k.clone(),
                )
            })
            .collect();
        tier1_victims
            .sort_unstable_by_key(|(not_demoted, last_used, _)| (*not_demoted, *last_used));
        for (_, _, victim) in tier1_victims {
            if ledger
                .live_bytes()
                .checked_add(needed)
                .is_some_and(|total| total <= budget)
            {
                break;
            }
            if let Some(slot) = self.raw_buffers.get_mut(&victim) {
                if slot.pins.load(Ordering::Acquire) == 0 {
                    if let Some(bytes) = slot.bytes.take() {
                        let size = slot.resident_bytes;
                        slot.resident_bytes = 0;
                        slot.reservation.shrink(0);
                        counters.sub_resident_tier1(size);
                        PoolCounters::inc(&counters.tier1_evictions);
                        dropped.raw.push(bytes);
                        if let Some(next) = freed.checked_add(size) {
                            freed = next;
                        }
                    }
                }
            }
        }

        if ledger
            .live_bytes()
            .checked_add(needed)
            .is_some_and(|total| total <= budget)
        {
            return (dropped, freed);
        }

        // Tier 2: evict inactive RawSabArchive metadata to EvictedArchiveReceipt (LRU).
        let mut tier2_victims: Vec<(u64, ArchiveKey)> = self
            .archives
            .iter()
            .filter_map(|(&k, slot)| {
                if exclude_archive == Some(k) {
                    return None;
                }
                match &slot.state {
                    ArchiveState::Resident {
                        pins, last_used, ..
                    } if pins.load(Ordering::Acquire) == 0 => {
                        Some((last_used.load(Ordering::Acquire), k))
                    }
                    _ => None,
                }
            })
            .collect();
        tier2_victims.sort_unstable_by_key(|&(last_used, _)| last_used);
        for (_, victim) in tier2_victims {
            if ledger
                .live_bytes()
                .checked_add(needed)
                .is_some_and(|total| total <= budget)
            {
                break;
            }
            if let Some(slot) = self.archives.get_mut(&victim) {
                let receipt = match &slot.state {
                    ArchiveState::Resident { archive, pins, .. }
                        if pins.load(Ordering::Acquire) == 0 =>
                    {
                        Some(EvictedArchiveReceipt::from_archive(archive))
                    }
                    _ => None,
                };
                if let Some(receipt) = receipt {
                    let prev =
                        std::mem::replace(&mut slot.state, ArchiveState::Evicted { receipt });
                    if let ArchiveState::Resident {
                        archive,
                        _reservation: reservation,
                        resident_bytes,
                        ..
                    } = prev
                    {
                        drop(reservation);
                        counters.sub_resident_tier2(resident_bytes);
                        PoolCounters::inc(&counters.tier2_evictions);
                        dropped.archives.push(archive);
                        if let Some(next) = freed.checked_add(resident_bytes) {
                            freed = next;
                        }
                    }
                }
            }
        }
        (dropped, freed)
    }

    /// LRU-evict unpinned Tier-1 raw byte buffers until total unpinned Tier-1
    /// bytes fit within `cap`, preserving all pinned buffers and Tier-2 metadata.
    fn evict_unpinned_tier1(&mut self, counters: &PoolCounters, cap: u64) -> DroppedEntries {
        let mut dropped = DroppedEntries::default();
        if counters.unpinned_tier1_bytes() <= cap {
            return dropped;
        }
        let mut victims: Vec<(bool, u64, RawBufferKey)> = self
            .raw_buffers
            .iter()
            .filter(|(_, slot)| slot.bytes.is_some() && slot.pins.load(Ordering::Acquire) == 0)
            .map(|(k, slot)| {
                (
                    !slot.demoted.load(Ordering::Acquire),
                    slot.last_used.load(Ordering::Acquire),
                    k.clone(),
                )
            })
            .collect();
        victims.sort_unstable_by_key(|(not_demoted, last_used, _)| (*not_demoted, *last_used));
        for (_, _, victim) in victims {
            if counters.unpinned_tier1_bytes() <= cap {
                break;
            }
            if let Some(slot) = self.raw_buffers.get_mut(&victim) {
                if slot.pins.load(Ordering::Acquire) == 0 {
                    if let Some(bytes) = slot.bytes.take() {
                        let size = slot.resident_bytes;
                        slot.resident_bytes = 0;
                        slot.reservation.shrink(0);
                        counters.sub_resident_tier1(size);
                        PoolCounters::inc(&counters.tier1_evictions);
                        dropped.raw.push(bytes);
                    }
                }
            }
        }
        dropped
    }

    /// LRU-evict unpinned Tier-2 [`RawSabArchive`] entries to receipts until
    /// total unpinned Tier-2 bytes fit within `max_unpinned_tier2_bytes`.
    fn trim_unpinned_tier2(
        &mut self,
        counters: &PoolCounters,
        max_unpinned_tier2_bytes: u64,
    ) -> (DroppedEntries, u64) {
        let mut dropped = DroppedEntries::default();
        let mut freed = 0_u64;
        if counters.unpinned_tier2_bytes() <= max_unpinned_tier2_bytes {
            return (dropped, freed);
        }
        let mut victims: Vec<(u64, ArchiveKey)> = self
            .archives
            .iter()
            .filter_map(|(&k, slot)| match &slot.state {
                ArchiveState::Resident {
                    pins, last_used, ..
                } if pins.load(Ordering::Acquire) == 0 => {
                    Some((last_used.load(Ordering::Acquire), k))
                }
                _ => None,
            })
            .collect();
        victims.sort_unstable_by_key(|&(last_used, _)| last_used);
        for (_, victim) in victims {
            if counters.unpinned_tier2_bytes() <= max_unpinned_tier2_bytes {
                break;
            }
            if let Some(slot) = self.archives.get_mut(&victim) {
                let receipt = match &slot.state {
                    ArchiveState::Resident { archive, pins, .. }
                        if pins.load(Ordering::Acquire) == 0 =>
                    {
                        Some(EvictedArchiveReceipt::from_archive(archive))
                    }
                    _ => None,
                };
                if let Some(receipt) = receipt {
                    let prev =
                        std::mem::replace(&mut slot.state, ArchiveState::Evicted { receipt });
                    if let ArchiveState::Resident {
                        archive,
                        _reservation: reservation,
                        resident_bytes,
                        ..
                    } = prev
                    {
                        drop(reservation);
                        counters.sub_resident_tier2(resident_bytes);
                        PoolCounters::inc(&counters.tier2_evictions);
                        dropped.archives.push(archive);
                        if let Some(next) = freed.checked_add(resident_bytes) {
                            freed = next;
                        }
                    }
                }
            }
        }
        (dropped, freed)
    }
}

/// Shared two-tier pool of raw history buffers, parsed [`RawSabArchive`]s,
/// and independent header-index cache entries.
pub(crate) struct HistoryArchivePool {
    ledger: MemoryLedger,
    unpinned_tier1_cap: u64,
    counters: PoolCounters,
    inner: RwLock<PoolInner>,
}

impl std::fmt::Debug for HistoryArchivePool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryArchivePool")
            .field("stats", &self.stats())
            .finish()
    }
}

impl Default for HistoryArchivePool {
    fn default() -> Self {
        Self::new()
    }
}

impl HistoryArchivePool {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::with_budget(DEFAULT_POOL_BUDGET_BYTES)
    }

    #[must_use]
    pub(crate) fn with_budget(bytes: u64) -> Self {
        Self::with_ledger(MemoryLedger::with_budget(bytes))
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_budget_and_unpinned_cap(bytes: u64, unpinned_tier1_cap: u64) -> Self {
        Self {
            ledger: MemoryLedger::with_budget(bytes),
            unpinned_tier1_cap,
            counters: PoolCounters::new(),
            inner: RwLock::new(PoolInner::new()),
        }
    }

    #[must_use]
    pub(crate) fn with_ledger(ledger: MemoryLedger) -> Self {
        Self {
            ledger,
            unpinned_tier1_cap: MAX_UNPINNED_TIER1_BYTES,
            counters: PoolCounters::new(),
            inner: RwLock::new(PoolInner::new()),
        }
    }

    #[must_use]
    pub(crate) fn ledger(&self) -> &MemoryLedger {
        &self.ledger
    }

    fn read(&self) -> RwLockReadGuard<'_, PoolInner> {
        self.inner.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, PoolInner> {
        self.inner.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Evict unpinned Tier-1 buffers first, then unpinned Tier-2 archives
    /// (outside the pool lock), until `needed` bytes fit in the pool ledger.
    /// Returns the number of bytes evicted.
    pub(crate) fn evict_unpinned_to_fit(&self, needed: u64) -> u64 {
        let budget = self.ledger.budget_bytes();
        if self
            .ledger
            .live_bytes()
            .checked_add(needed)
            .is_some_and(|total| total <= budget)
        {
            return 0;
        }
        if self.counters.resident_tier1_bytes.load(Ordering::Acquire) == 0
            && self.counters.resident_tier2_bytes.load(Ordering::Acquire) == 0
        {
            return 0;
        }
        let mut inner = self.write();
        let (dropped, freed) = inner.evict_for(&self.ledger, &self.counters, needed, None, None);
        drop(inner);
        drop(dropped);
        freed
    }

    /// Evict unpinned Tier-2 [`RawSabArchive`] entries (outside the pool lock)
    /// until total unpinned Tier-2 bytes fit within `max_unpinned_tier2_bytes`.
    /// Returns the number of bytes evicted.
    pub(crate) fn trim_unpinned_tier2(&self, max_unpinned_tier2_bytes: u64) -> u64 {
        if self.counters.resident_tier2_bytes.load(Ordering::Acquire) <= max_unpinned_tier2_bytes {
            return 0;
        }
        let mut inner = self.write();
        let (dropped, freed) = inner.trim_unpinned_tier2(&self.counters, max_unpinned_tier2_bytes);
        drop(inner);
        drop(dropped);
        freed
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn unpinned_tier1_bytes(&self) -> u64 {
        self.counters.unpinned_tier1_bytes()
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn unpinned_tier2_bytes(&self) -> u64 {
        self.counters.unpinned_tier2_bytes()
    }

    /// Total unpinned Tier-1 + Tier-2 bytes that can be evicted without touching active leases.
    #[must_use]
    pub(crate) fn evictable_bytes(&self) -> u64 {
        let t1 = self.counters.unpinned_tier1_bytes();
        let t2 = self.counters.unpinned_tier2_bytes();
        t1.checked_add(t2).unwrap_or_else(|| t1.max(t2))
    }

    /// Total currently pinned Tier-1 + Tier-2 bytes held by active leases.
    #[must_use]
    pub(crate) fn pinned_bytes(&self) -> u64 {
        let t1 = self.counters.pinned_tier1_bytes.load(Ordering::Acquire);
        let t2 = self.counters.pinned_tier2_bytes.load(Ordering::Acquire);
        t1.checked_add(t2).unwrap_or_else(|| t1.max(t2))
    }

    #[must_use]
    pub(crate) fn stats(&self) -> PoolStats {
        let inner = self.read();
        let resident_raw_buffers = inner
            .raw_buffers
            .values()
            .filter(|slot| slot.bytes.is_some())
            .count();
        let mut resident_archives = 0_usize;
        let mut evicted_archives = 0_usize;
        for slot in inner.archives.values() {
            match slot.state {
                ArchiveState::Resident { .. } => {
                    if let Some(next) = resident_archives.checked_add(1) {
                        resident_archives = next;
                    }
                }
                ArchiveState::Evicted { .. } => {
                    if let Some(next) = evicted_archives.checked_add(1) {
                        evicted_archives = next;
                    }
                }
                ArchiveState::Empty | ArchiveState::Rejected => {}
            }
        }
        PoolStats {
            resident_raw_buffers,
            resident_archives,
            evicted_archives,
            tier1_evictions: self.counters.tier1_evictions.load(Ordering::Relaxed),
            tier2_evictions: self.counters.tier2_evictions.load(Ordering::Relaxed),
            tier2_rebuilds: self.counters.tier2_rebuilds.load(Ordering::Relaxed),
            archive_hits: self.counters.archive_hits.load(Ordering::Relaxed),
            raw_hits: self.counters.raw_hits.load(Ordering::Relaxed),
            ledger_live_bytes: self.ledger.live_bytes(),
        }
    }

    /// Opportunistically cache an uncompressed history buffer in Tier 1.
    /// Evicts older inactive buffers if needed; returns `false` without
    /// caching when the buffer alone exceeds the remaining soft budget.
    pub(crate) fn cache_raw_bytes(&self, key: RawBufferKey, bytes: Arc<[u8]>) -> bool {
        {
            let inner = self.read();
            if let Some(slot) = inner.raw_buffers.get(&key) {
                if slot.bytes.is_some() {
                    let stamp = self.counters.tick();
                    slot.last_used.store(stamp, Ordering::Release);
                    return true;
                }
            }
        }
        let size = u64_from_index(bytes.len());
        let mut inner = self.write();
        if let Some(slot) = inner.raw_buffers.get(&key) {
            if slot.bytes.is_some() {
                let stamp = self.counters.tick();
                slot.last_used.store(stamp, Ordering::Release);
                return true;
            }
        }
        let (dropped, _) = inner.evict_for(&self.ledger, &self.counters, size, Some(&key), None);
        let Some(reservation) = self.ledger.try_reserve(size) else {
            drop(inner);
            drop(dropped);
            return false;
        };
        let stamp = self.counters.tick();
        self.counters.add_resident_tier1(size);
        let prev = inner.raw_buffers.insert(
            key,
            RawBufferSlot {
                bytes: Some(bytes),
                reservation,
                resident_bytes: size,
                pins: AtomicUsize::new(0),
                last_used: AtomicU64::new(stamp),
                demoted: AtomicBool::new(false),
            },
        );
        drop(inner);
        drop(dropped);
        drop(prev);
        true
    }

    /// Lease an uncompressed history buffer, reusing a Tier-1 hit or loading
    /// it on demand via `load` (outside the pool lock). The buffer is pinned
    /// for the lifetime of the returned [`RawBufferLease`] and becomes
    /// individually evictable as soon as the lease drops.
    pub(crate) fn lease_raw_bytes(
        self: &Arc<Self>,
        key: RawBufferKey,
        authority: ExecutionAuthority,
        load: impl FnOnce() -> Result<Arc<[u8]>, CodecError>,
    ) -> Result<RawBufferLease, CodecError> {
        {
            let inner = self.read();
            if let Some(slot) = inner.raw_buffers.get(&key) {
                if let Some(bytes) = slot.bytes.as_ref() {
                    let prev = slot.pins.fetch_add(1, Ordering::AcqRel);
                    if prev == 0 {
                        self.counters.add_pinned_tier1(slot.resident_bytes);
                    }
                    let stamp = self.counters.tick();
                    slot.last_used.store(stamp, Ordering::Release);
                    let bytes = Arc::clone(bytes);
                    PoolCounters::inc(&self.counters.raw_hits);
                    return Ok(RawBufferLease {
                        pool: Arc::clone(self),
                        key,
                        bytes,
                        pinned_in_pool: true,
                    });
                }
            }
        }
        let loaded = load()?;
        let size = u64_from_index(loaded.len());
        let mut inner = self.write();
        if let Some(slot) = inner.raw_buffers.get(&key) {
            if let Some(bytes) = slot.bytes.as_ref() {
                let prev = slot.pins.fetch_add(1, Ordering::AcqRel);
                if prev == 0 {
                    self.counters.add_pinned_tier1(slot.resident_bytes);
                }
                let stamp = self.counters.tick();
                slot.last_used.store(stamp, Ordering::Release);
                let bytes = Arc::clone(bytes);
                PoolCounters::inc(&self.counters.raw_hits);
                return Ok(RawBufferLease {
                    pool: Arc::clone(self),
                    key,
                    bytes,
                    pinned_in_pool: true,
                });
            }
        }
        let (dropped, _) = inner.evict_for(&self.ledger, &self.counters, size, Some(&key), None);
        let reservation = match authority {
            ExecutionAuthority::GlobalCoordinator => self
                .ledger
                .try_reserve(size)
                .unwrap_or_else(|| self.ledger.reserve_mandatory(size)),
            ExecutionAuthority::SpeculativeWorker => match self.ledger.try_reserve(size) {
                Some(res) => res,
                None => {
                    drop(inner);
                    drop(dropped);
                    return Ok(RawBufferLease {
                        pool: Arc::clone(self),
                        key,
                        bytes: loaded,
                        pinned_in_pool: false,
                    });
                }
            },
        };
        let stamp = self.counters.tick();
        self.counters.add_resident_tier1(size);
        self.counters.add_pinned_tier1(size);
        let prev = inner.raw_buffers.insert(
            key.clone(),
            RawBufferSlot {
                bytes: Some(Arc::clone(&loaded)),
                reservation,
                resident_bytes: size,
                pins: AtomicUsize::new(1),
                last_used: AtomicU64::new(stamp),
                demoted: AtomicBool::new(false),
            },
        );
        drop(inner);
        drop(dropped);
        drop(prev);
        Ok(RawBufferLease {
            pool: Arc::clone(self),
            key,
            bytes: loaded,
            pinned_in_pool: true,
        })
    }

    /// Return a cloned handle to a Tier-1 resident raw buffer if present,
    /// updating LRU and hit stats without re-inflating or pinning.
    pub(crate) fn get_raw_bytes(&self, key: &RawBufferKey) -> Option<Arc<[u8]>> {
        let inner = self.read();
        if let Some(slot) = inner.raw_buffers.get(key) {
            if let Some(bytes) = slot.bytes.as_ref() {
                let stamp = self.counters.tick();
                slot.last_used.store(stamp, Ordering::Release);
                let bytes = Arc::clone(bytes);
                PoolCounters::inc(&self.counters.raw_hits);
                return Some(bytes);
            }
        }
        None
    }

    /// Immediately evict an unpinned Tier-1 raw buffer for `key`, preserving
    /// any pinned buffer and Tier-2 [`RawSabArchive`] metadata.
    pub(crate) fn release_raw_if_unpinned(&self, key: &RawBufferKey) -> bool {
        let mut inner = self.write();
        let Some(slot) = inner.raw_buffers.get_mut(key) else {
            return false;
        };
        if slot.pins.load(Ordering::Acquire) != 0 {
            return false;
        }
        let Some(bytes) = slot.bytes.take() else {
            return false;
        };
        let size = slot.resident_bytes;
        slot.resident_bytes = 0;
        slot.reservation.shrink(0);
        self.counters.sub_resident_tier1(size);
        PoolCounters::inc(&self.counters.tier1_evictions);
        drop(inner);
        drop(bytes);
        true
    }

    /// Demote a Tier-1 buffer after binding so eviction drops consumed buffers
    /// before unconsumed scan buffers.
    pub(crate) fn demote_raw_after_bind(&self, key: &RawBufferKey) {
        let evict = {
            let inner = self.read();
            if let Some(slot) = inner.raw_buffers.get(key) {
                if slot.bytes.is_some() {
                    slot.demoted.store(true, Ordering::Release);
                    slot.pins.load(Ordering::Acquire) == 0
                        && self.counters.unpinned_tier1_bytes() > self.unpinned_tier1_cap
                } else {
                    false
                }
            } else {
                false
            }
        };
        if evict {
            let mut inner = self.write();
            let dropped = inner.evict_unpinned_tier1(&self.counters, self.unpinned_tier1_cap);
            drop(inner);
            drop(dropped);
        }
    }

    fn unpin_raw(&self, key: &RawBufferKey) {
        let needs_evict = {
            let inner = self.read();
            let mut needs = false;
            if let Some(slot) = inner.raw_buffers.get(key) {
                let prev = slot.pins.fetch_sub(1, Ordering::AcqRel);
                debug_assert!(prev > 0);
                if prev == 1 {
                    self.counters.sub_pinned_tier1(slot.resident_bytes);
                    needs = self.counters.unpinned_tier1_bytes() > self.unpinned_tier1_cap;
                }
            }
            needs
        };
        if needs_evict {
            let mut inner = self.write();
            let dropped = inner.evict_unpinned_tier1(&self.counters, self.unpinned_tier1_cap);
            drop(inner);
            drop(dropped);
        }
    }

    fn unpin_archive(&self, key: ArchiveKey, expected: &Arc<RawSabArchive>) {
        let inner = self.read();
        if let Some(slot) = inner.archives.get(&key) {
            if let ArchiveState::Resident {
                archive,
                resident_bytes,
                pins,
                ..
            } = &slot.state
            {
                if Arc::ptr_eq(archive, expected) {
                    let prev = pins.fetch_sub(1, Ordering::AcqRel);
                    debug_assert!(prev > 0);
                    if prev == 1 {
                        self.counters.sub_pinned_tier2(*resident_bytes);
                    }
                }
            }
        }
    }

    /// Look up or build the [`RawSabArchive`] for `identity` from `bytes`,
    /// preserving its [`ArchiveKey`] across Tier-2 eviction and rebuild.
    ///
    /// Never charges `ctx`; `RawSabArchive::build_from_boundary` runs on a
    /// resumed checkpoint and records its admission in `unbound_parse_trace`.
    pub(crate) fn get_or_build<'b>(
        self: &Arc<Self>,
        ctx: &DecodeContext<'_>,
        identity: &ArchiveIdentity,
        bytes: &'b [u8],
        authority: ExecutionAuthority,
    ) -> Result<PooledArchiveOutcome<'b>, CodecError> {
        let lookup = {
            let inner = self.read();
            if let Some(&key) = inner.identities.get(identity) {
                match inner.archives.get(&key).map(|slot| &slot.state) {
                    Some(ArchiveState::Resident {
                        archive,
                        resident_bytes,
                        pins,
                        last_used,
                        ..
                    }) => {
                        if archive.lease(bytes).is_some() {
                            let prev = pins.fetch_add(1, Ordering::AcqRel);
                            if prev == 0 {
                                self.counters.add_pinned_tier2(*resident_bytes);
                            }
                            let stamp = self.counters.tick();
                            last_used.store(stamp, Ordering::Release);
                            let archive = Arc::clone(archive);
                            PoolCounters::inc(&self.counters.archive_hits);
                            return Ok(PooledArchiveOutcome::Built(PooledArchiveLease {
                                pool: Arc::clone(self),
                                key,
                                archive,
                                bytes: LeasedBytes::Borrowed(bytes),
                                pinned_in_pool: true,
                            }));
                        }
                        Some((key, false))
                    }
                    Some(ArchiveState::Rejected) => {
                        return Ok(PooledArchiveOutcome::Rejected);
                    }
                    Some(ArchiveState::Evicted { receipt }) => {
                        debug_assert_eq!(receipt.key, key);
                        Some((key, true))
                    }
                    Some(ArchiveState::Empty) | None => Some((key, false)),
                }
            } else {
                None
            }
        };

        let (key, was_evicted) = match lookup {
            Some(found) => found,
            None => {
                let mut inner = self.write();
                let key = inner.key_for(identity);
                match inner.archives.get(&key).map(|slot| &slot.state) {
                    Some(ArchiveState::Resident {
                        archive,
                        resident_bytes,
                        pins,
                        last_used,
                        ..
                    }) => {
                        if archive.lease(bytes).is_some() {
                            let prev = pins.fetch_add(1, Ordering::AcqRel);
                            if prev == 0 {
                                self.counters.add_pinned_tier2(*resident_bytes);
                            }
                            let stamp = self.counters.tick();
                            last_used.store(stamp, Ordering::Release);
                            let archive = Arc::clone(archive);
                            PoolCounters::inc(&self.counters.archive_hits);
                            return Ok(PooledArchiveOutcome::Built(PooledArchiveLease {
                                pool: Arc::clone(self),
                                key,
                                archive,
                                bytes: LeasedBytes::Borrowed(bytes),
                                pinned_in_pool: true,
                            }));
                        }
                        (key, false)
                    }
                    Some(ArchiveState::Rejected) => {
                        return Ok(PooledArchiveOutcome::Rejected);
                    }
                    Some(ArchiveState::Evicted { receipt }) => {
                        debug_assert_eq!(receipt.key, key);
                        (key, true)
                    }
                    Some(ArchiveState::Empty) | None => (key, false),
                }
            }
        };

        let outcome = RawSabArchive::build_from_boundary(
            ctx,
            key,
            bytes,
            identity.width,
            identity.history_boundary,
        )?;
        Ok(self.install_built(
            key,
            was_evicted,
            outcome,
            LeasedBytes::Borrowed(bytes),
            authority,
        ))
    }

    /// Acquire a lease on a previously registered [`ArchiveKey`], reloading
    /// raw bytes via `load_bytes` and transparently rebuilding the
    /// [`RawSabArchive`] if Tier 2 evicted it to an [`EvictedArchiveReceipt`].
    pub(crate) fn lease_by_key(
        self: &Arc<Self>,
        ctx: &DecodeContext<'_>,
        key: ArchiveKey,
        authority: ExecutionAuthority,
        load_bytes: impl FnOnce() -> Result<Arc<[u8]>, CodecError>,
    ) -> Result<Option<PooledArchiveLease<'static>>, CodecError> {
        let identity = {
            let inner = self.read();
            match inner.archives.get(&key) {
                Some(slot) => slot.identity.clone(),
                None => return Ok(None),
            }
        };
        let raw_lease = self.lease_raw_bytes(identity.raw.clone(), authority, load_bytes)?;
        let was_evicted = {
            let inner = self.read();
            match inner.archives.get(&key).map(|slot| &slot.state) {
                Some(ArchiveState::Resident {
                    archive,
                    resident_bytes,
                    pins,
                    last_used,
                    ..
                }) => {
                    if archive.lease(&raw_lease).is_some() {
                        let prev = pins.fetch_add(1, Ordering::AcqRel);
                        if prev == 0 {
                            self.counters.add_pinned_tier2(*resident_bytes);
                        }
                        let stamp = self.counters.tick();
                        last_used.store(stamp, Ordering::Release);
                        let archive = Arc::clone(archive);
                        PoolCounters::inc(&self.counters.archive_hits);
                        return Ok(Some(PooledArchiveLease {
                            pool: Arc::clone(self),
                            key,
                            archive,
                            bytes: LeasedBytes::Raw(raw_lease),
                            pinned_in_pool: true,
                        }));
                    }
                    false
                }
                Some(ArchiveState::Rejected) => return Ok(None),
                Some(ArchiveState::Evicted { receipt }) => {
                    debug_assert_eq!(receipt.key, key);
                    true
                }
                Some(ArchiveState::Empty) | None => false,
            }
        };
        let outcome = RawSabArchive::build_from_boundary(
            ctx,
            key,
            &raw_lease,
            identity.width,
            identity.history_boundary,
        )?;
        match self.install_built(
            key,
            was_evicted,
            outcome,
            LeasedBytes::Raw(raw_lease),
            authority,
        ) {
            PooledArchiveOutcome::Built(lease) => Ok(Some(lease)),
            PooledArchiveOutcome::Rejected | PooledArchiveOutcome::Refused => Ok(None),
        }
    }

    fn install_built<'b>(
        self: &Arc<Self>,
        key: ArchiveKey,
        was_evicted: bool,
        outcome: ArchiveOutcome,
        bytes: LeasedBytes<'b>,
        authority: ExecutionAuthority,
    ) -> PooledArchiveOutcome<'b> {
        match outcome {
            ArchiveOutcome::Refused => PooledArchiveOutcome::Refused,
            ArchiveOutcome::Rejected { .. } => {
                let mut inner = self.write();
                if let Some(slot) = inner.archives.get_mut(&key) {
                    if !matches!(slot.state, ArchiveState::Resident { .. }) {
                        slot.state = ArchiveState::Rejected;
                    }
                }
                PooledArchiveOutcome::Rejected
            }
            ArchiveOutcome::Built(boxed) => {
                let built: Arc<RawSabArchive> = Arc::from(boxed);
                let resident = built.resident_bytes();
                let mut inner = self.write();
                let stamp = self.counters.tick();
                if let Some(slot) = inner.archives.get(&key) {
                    if let ArchiveState::Resident {
                        archive,
                        resident_bytes,
                        pins,
                        last_used,
                        ..
                    } = &slot.state
                    {
                        if archive.lease(bytes.as_slice()).is_some() {
                            let prev = pins.fetch_add(1, Ordering::AcqRel);
                            if prev == 0 {
                                self.counters.add_pinned_tier2(*resident_bytes);
                            }
                            last_used.store(stamp, Ordering::Release);
                            let archive = Arc::clone(archive);
                            PoolCounters::inc(&self.counters.archive_hits);
                            drop(inner);
                            drop(built);
                            return PooledArchiveOutcome::Built(PooledArchiveLease {
                                pool: Arc::clone(self),
                                key,
                                archive,
                                bytes,
                                pinned_in_pool: true,
                            });
                        }
                    }
                }
                let exclude_raw = inner
                    .archives
                    .get(&key)
                    .map(|slot| slot.identity.raw.clone());
                let (mut dropped, _) = inner.evict_for(
                    &self.ledger,
                    &self.counters,
                    resident,
                    exclude_raw.as_ref(),
                    Some(key),
                );
                let reservation = match authority {
                    ExecutionAuthority::GlobalCoordinator => self
                        .ledger
                        .try_reserve(resident)
                        .unwrap_or_else(|| self.ledger.reserve_mandatory(resident)),
                    ExecutionAuthority::SpeculativeWorker => {
                        match self.ledger.try_reserve(resident) {
                            Some(res) => res,
                            None => {
                                drop(inner);
                                drop(dropped);
                                return PooledArchiveOutcome::Built(PooledArchiveLease {
                                    pool: Arc::clone(self),
                                    key,
                                    archive: built,
                                    bytes,
                                    pinned_in_pool: false,
                                });
                            }
                        }
                    }
                };
                if was_evicted {
                    PoolCounters::inc(&self.counters.tier2_rebuilds);
                }
                if let Some(slot) = inner.archives.get_mut(&key) {
                    self.counters.add_resident_tier2(resident);
                    self.counters.add_pinned_tier2(resident);
                    let prev = std::mem::replace(
                        &mut slot.state,
                        ArchiveState::Resident {
                            archive: Arc::clone(&built),
                            _reservation: reservation,
                            resident_bytes: resident,
                            pins: AtomicUsize::new(1),
                            last_used: AtomicU64::new(stamp),
                        },
                    );
                    if let ArchiveState::Resident {
                        archive: old_archive,
                        _reservation: old_res,
                        resident_bytes: old_bytes,
                        pins: old_pins,
                        ..
                    } = prev
                    {
                        self.counters.sub_resident_tier2(old_bytes);
                        if old_pins.into_inner() > 0 {
                            self.counters.sub_pinned_tier2(old_bytes);
                        }
                        drop(old_res);
                        dropped.archives.push(old_archive);
                    }
                }
                drop(inner);
                drop(dropped);
                PooledArchiveOutcome::Built(PooledArchiveLease {
                    pool: Arc::clone(self),
                    key,
                    archive: built,
                    bytes,
                    pinned_in_pool: true,
                })
            }
        }
    }

    /// Independent header index lookup keyed by `(scope, stream, width, boundary)`.
    /// Preserves boundary-`0` vs `history_boundary` independence and never
    /// interferes with [`RawSabArchive`] outcomes.
    pub(crate) fn header_index(
        &self,
        scope: &str,
        stream: &str,
        width: RefWidth,
        boundary: usize,
        bytes: &[u8],
    ) -> Option<HistoryHeaderIndex> {
        let raw_key = RawBufferKey::new(scope, stream);
        let cache_key = HistoryHeaderKey {
            stream: if scope.is_empty() {
                stream.to_owned()
            } else {
                format!("{scope}::{stream}")
            },
            width,
            boundary,
        };
        let cached_framing = {
            let inner = self.read();
            if let Some(cached) = inner.headers.get(&cache_key) {
                return cached.clone();
            }
            inner.full_framings.get(&raw_key).cloned()
        };
        let (computed_framing, parsed) = match cached_framing {
            Some(scan) => {
                let sliced = scan.slice_for_boundary(bytes, boundary);
                let parsed = HistoryHeaderIndex::read_from_framing(bytes, width, &sliced);
                (None, parsed)
            }
            None => {
                let scan = HistoryFraming::scan(bytes, width, 0);
                let sliced = scan.slice_for_boundary(bytes, boundary);
                let parsed = HistoryHeaderIndex::read_from_framing(bytes, width, &sliced);
                (Some(scan), parsed)
            }
        };
        let mut inner = self.write();
        if let Some(scan) = computed_framing {
            inner.full_framings.entry(raw_key).or_insert(scan);
        }
        inner.headers.entry(cache_key).or_insert(parsed).clone()
    }

    /// Explicitly evict an unpinned Tier-2 archive to its [`EvictedArchiveReceipt`].
    #[cfg(test)]
    pub(crate) fn evict_tier2_key(&self, key: ArchiveKey) -> bool {
        let mut inner = self.write();
        let Some(slot) = inner.archives.get_mut(&key) else {
            return false;
        };
        let receipt = match &slot.state {
            ArchiveState::Resident { archive, pins, .. } if pins.load(Ordering::Acquire) == 0 => {
                Some(EvictedArchiveReceipt::from_archive(archive))
            }
            _ => None,
        };
        let Some(receipt) = receipt else {
            return false;
        };
        let prev = std::mem::replace(&mut slot.state, ArchiveState::Evicted { receipt });
        let dropped = match prev {
            ArchiveState::Resident {
                archive,
                _reservation: reservation,
                resident_bytes,
                ..
            } => {
                drop(reservation);
                self.counters.sub_resident_tier2(resident_bytes);
                PoolCounters::inc(&self.counters.tier2_evictions);
                Some(archive)
            }
            _ => None,
        };
        drop(inner);
        drop(dropped);
        true
    }

    /// Inspect whether `key` currently sits in Tier-2 evicted receipt form.
    #[cfg(test)]
    pub(crate) fn evicted_receipt(&self, key: ArchiveKey) -> Option<EvictedArchiveReceipt> {
        let inner = self.read();
        match inner.archives.get(&key).map(|slot| &slot.state) {
            Some(ArchiveState::Evicted { receipt, .. }) => Some(*receipt),
            _ => None,
        }
    }

    /// Inspect whether a raw entry buffer is currently resident in Tier 1.
    #[cfg(test)]
    pub(crate) fn is_raw_resident(&self, key: &RawBufferKey) -> bool {
        let inner = self.read();
        inner
            .raw_buffers
            .get(key)
            .is_some_and(|slot| slot.bytes.is_some())
    }
}

/// RAII lease over a Tier-1 raw history byte buffer. Dropping unpins the
/// buffer so it can be evicted individually under budget.
pub(crate) struct RawBufferLease {
    pool: Arc<HistoryArchivePool>,
    key: RawBufferKey,
    bytes: Arc<[u8]>,
    pinned_in_pool: bool,
}

impl RawBufferLease {
    #[must_use]
    pub(crate) fn as_arc(&self) -> &Arc<[u8]> {
        &self.bytes
    }
}

impl Deref for RawBufferLease {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &[u8] {
        &self.bytes
    }
}

impl Drop for RawBufferLease {
    fn drop(&mut self) {
        if self.pinned_in_pool {
            self.pool.unpin_raw(&self.key);
        }
    }
}

enum LeasedBytes<'b> {
    Borrowed(&'b [u8]),
    Raw(RawBufferLease),
}

impl LeasedBytes<'_> {
    #[inline]
    fn as_slice(&self) -> &[u8] {
        match self {
            Self::Borrowed(bytes) => bytes,
            Self::Raw(lease) => lease,
        }
    }
}

/// Result of acquiring a pooled [`RawSabArchive`].
pub(crate) enum PooledArchiveOutcome<'b> {
    Built(PooledArchiveLease<'b>),
    Rejected,
    Refused,
}

/// RAII lease pinning one [`RawSabArchive`] and its matching raw stream bytes.
pub(crate) struct PooledArchiveLease<'b> {
    pool: Arc<HistoryArchivePool>,
    key: ArchiveKey,
    archive: Arc<RawSabArchive>,
    bytes: LeasedBytes<'b>,
    pinned_in_pool: bool,
}

impl PooledArchiveLease<'_> {
    #[must_use]
    pub(crate) const fn key(&self) -> ArchiveKey {
        self.key
    }

    #[must_use]
    pub(crate) fn archive(&self) -> &RawSabArchive {
        &self.archive
    }

    pub(crate) fn lease(&self) -> Result<ArchiveLease<'_>, CodecError> {
        self.archive
            .lease(self.bytes.as_slice())
            .ok_or_else(|| CodecError::malformed("pooled history archive bytes mismatch"))
    }

    #[must_use]
    pub(crate) fn ledger(&self) -> &MemoryLedger {
        self.pool.ledger()
    }

    #[cfg(test)]
    pub(crate) fn bytes_ptr(&self) -> *const u8 {
        self.bytes.as_slice().as_ptr()
    }
}

impl Drop for PooledArchiveLease<'_> {
    fn drop(&mut self) {
        if self.pinned_in_pool {
            self.pool.unpin_archive(self.key, &self.archive);
        }
    }
}

/// Build a [`SubtypeTable`] for legacy ASM decoders by materializing ONLY the
/// revisions of `lease` that open a subtype scope (`HAS_SUBTYPE_OPEN`). Every
/// materialized record is dropped before returning, leaving zero extra pins.
pub(crate) fn subtype_table_from_lease(
    lease: &ArchiveLease<'_>,
    ledger: &MemoryLedger,
    authority: ExecutionAuthority,
) -> Result<SubtypeTable, MaterializeError> {
    let archive = lease.archive();
    let mut records = Vec::new();
    for index in 0..archive.revision_count() {
        let Ok(revision) = i64::try_from(index) else {
            break;
        };
        let Some(key) = archive.record_key(revision) else {
            continue;
        };
        if archive
            .meta(key)
            .is_some_and(|meta| meta.has(RevisionMeta::HAS_SUBTYPE_OPEN))
        {
            records.push(lease.materialize_as(key, ledger, authority)?);
        }
    }
    let refs: Vec<&_> = records
        .iter()
        .map(cadmpeg_asm::history::ArchivedRecord::as_record)
        .collect();
    let version = archive
        .save_format_version()
        .and_then(|version| u32::try_from(version).ok());
    Ok(SubtypeTable::from_record_refs(&refs).with_save_format_version(version))
}

thread_local! {
    static ACTIVE_POOL: RefCell<Option<(Arc<HistoryArchivePool>, String)>> =
        const { RefCell::new(None) };
}

/// Bind `pool` and `scope` (empty for standalone, member path for `.f3z`) for
/// the duration of `f` so downstream consumers (`compared_since`,
/// `StateReader`) share the session's [`HistoryArchivePool`] without altering
/// external call signatures.
pub(crate) fn with_active_pool<R>(
    pool: &Arc<HistoryArchivePool>,
    scope: impl Into<String>,
    f: impl FnOnce() -> R,
) -> R {
    struct Reset(Option<(Arc<HistoryArchivePool>, String)>);
    impl Drop for Reset {
        fn drop(&mut self) {
            ACTIVE_POOL.with(|slot| {
                *slot.borrow_mut() = self.0.take();
            });
        }
    }
    let prev = ACTIVE_POOL.with(|slot| slot.borrow_mut().replace((Arc::clone(pool), scope.into())));
    let _guard = Reset(prev);
    f()
}

/// The active session's [`HistoryArchivePool`] and scope on this thread, if any.
pub(crate) fn active_pool() -> Option<(Arc<HistoryArchivePool>, String)> {
    ACTIVE_POOL.with(|slot| slot.borrow().clone())
}

/// Re-bind a captured [`active_pool`] on a worker thread (or run `f` directly
/// when no session pool is active).
pub(crate) fn with_optional_active_pool<R>(
    active: Option<&(Arc<HistoryArchivePool>, String)>,
    f: impl FnOnce() -> R,
) -> R {
    match active {
        Some((pool, scope)) => with_active_pool(pool, scope.as_str(), f),
        None => f(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::stored_states::{Blob, HeadBodies, Sink, StateReader, StateRecords, Want};
    use crate::test_support::history_stream::DesignScale;
    use cadmpeg_asm::test_support::carrier::{
        put_fields, put_header, put_int, put_name, put_plain, put_state, REF,
    };
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    use cadmpeg_ir::brep::Topology;
    use cadmpeg_ir::units::Tolerances;
    use std::collections::BTreeSet;

    struct CollectingSink {
        head: Option<Topology>,
        states: Vec<(i64, Result<usize, String>)>,
    }

    impl Sink for CollectingSink {
        fn head(&mut self, records: Topology, _sequence: u64) {
            self.head = Some(records);
        }

        fn state(&mut self, want: &Want, records: Result<StateRecords, String>) {
            self.states
                .push((want.state, records.map(|r| r.records.bodies.len())));
        }
    }

    #[test]
    fn t3_tight_max_entities_replay_rejection_fallback_and_zero_rematerialization_charges() {
        let bytes = DesignScale {
            states: 4,
            bodies: 4,
            faces_per_body: 1,
            updates_per_state: 1,
        }
        .history_smbh();
        let blob = Blob {
            bytes: &bytes,
            stream: "BREP.0.smbh",
            width: RefWidth::Eight,
            namespace: None,
            history_boundary: 0,
        };
        let pool = Arc::new(HistoryArchivePool::new());

        // 1. Normal budget: first compared_since builds into pool; second hits pool in O(1)
        //    via unbound_parse_trace replay without rebuilding!
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
        let (same_first, usage_after_first, same_second, usage_after_second) =
            with_active_pool(&pool, "", || {
                let first =
                    crate::history::stored_states::same_geometry_since(&ctx, &blob, 1).unwrap();
                let u1 = ctx.usage();
                let second =
                    crate::history::stored_states::same_geometry_since(&ctx, &blob, 1).unwrap();
                let u2 = ctx.usage();
                (first, u1, second, u2)
            });
        assert_eq!(same_first, same_second);
        assert!(usage_after_first.entities > 0);
        assert_eq!(
            usage_after_second.entities,
            usage_after_first.entities * 2,
            "second O(1) trace replay must charge the exact same logical entity delta"
        );
        assert!(
            pool.stats().archive_hits >= 1,
            "second compared_since must reuse pooled RawSabArchive"
        );

        // 2. Lazy rematerialization and Tier-2 rebuild charge ZERO entities on caller ctx!
        let identity = ArchiveIdentity {
            raw: RawBufferKey::new("", blob.stream),
            width: blob.width,
            history_boundary: 0,
        };
        let usage_before_mat = ctx.usage();
        let key = {
            let PooledArchiveOutcome::Built(pooled) = pool
                .get_or_build(
                    &ctx,
                    &identity,
                    &bytes,
                    ExecutionAuthority::GlobalCoordinator,
                )
                .unwrap()
            else {
                panic!("expected built archive");
            };
            assert!(
                std::ptr::eq(pooled.bytes_ptr(), bytes.as_ptr()),
                "get_or_build must borrow caller slice with zero Arc copy"
            );
            let lease = pooled.lease().unwrap();
            let first_key = lease.archive().record_key(0).unwrap();
            let _rec = lease
                .materialize_as(
                    first_key,
                    pool.ledger(),
                    ExecutionAuthority::GlobalCoordinator,
                )
                .unwrap();
            let _subtypes = subtype_table_from_lease(
                &lease,
                pool.ledger(),
                ExecutionAuthority::GlobalCoordinator,
            )
            .unwrap();
            pooled.key()
        };
        assert!(pool.evict_tier2_key(key));
        assert!(pool.evicted_receipt(key).is_some());
        let rebuilt = pool
            .lease_by_key(&ctx, key, ExecutionAuthority::GlobalCoordinator, || {
                Ok(Arc::from(bytes.as_slice()))
            })
            .unwrap()
            .expect("Tier-2 evicted archive must rebuild on demand");
        assert_eq!(rebuilt.key(), key);
        assert_eq!(pool.stats().tier2_rebuilds, 1);
        drop(rebuilt);
        assert_eq!(
            ctx.usage(),
            usage_before_mat,
            "lazy record materialization, subtype build, and Tier-2 rebuild must charge ZERO on ctx"
        );

        // 3. Tight max_entities: trace replay is rejected and falls back cleanly to original
        //    bounded framing inside task(...)!
        let mut tight = DecodePolicy::service();
        tight.limits.max_entities = usage_after_first.entities.saturating_sub(1).max(1);
        let tight_arena = DecodeArena::new();
        let (tight_ctx, _) = DecodeContext::from_root_bytes(&bytes, &tight_arena, &tight).unwrap();
        let tight_reader = StateReader::new(Tolerances::default(), 1 << 20);
        let current = BTreeSet::new();
        let unconsumed = BTreeSet::new();
        let keys = BTreeSet::new();
        let held = HeadBodies {
            prefix: "",
            current: &current,
            unconsumed: &unconsumed,
            unnamed: false,
            null_keys: false,
            ordinal_keys: false,
            keys: &keys,
        };
        let mut sink = CollectingSink {
            head: None,
            states: Vec::new(),
        };
        let tight_res = with_active_pool(&pool, "", || {
            tight_reader.read_with_workers(&tight_ctx, &blob, &held, &BTreeSet::new(), &mut sink, 1)
        });
        assert!(
            matches!(tight_res, Ok(Err(_)) | Err(CodecError::ResourceLimit(_))),
            "tight max_entities must refuse via bounded framing fallback"
        );

        // Retrying with sufficient max_entities succeeds cleanly from the SAME pool!
        let ok_arena = DecodeArena::new();
        let (ok_ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &ok_arena, &DecodePolicy::service()).unwrap();
        let ok_reader = StateReader::new(Tolerances::default(), 1 << 20);
        let mut ok_sink = CollectingSink {
            head: None,
            states: Vec::new(),
        };
        let ok_res = with_active_pool(&pool, "", || {
            ok_reader.read_with_workers(&ok_ctx, &blob, &held, &BTreeSet::new(), &mut ok_sink, 1)
        })
        .unwrap();
        assert!(ok_res.is_ok(), "retry with sufficient budget must succeed");
    }

    #[test]
    fn t3_independent_boundary_zero_header_scan_vs_history_boundary_archive_outcomes() {
        let width = RefWidth::Eight;
        // Stream A: solved prefix embeds raw `\x11\x0d\x0bdelta_state\xff\xff` inside a string,
        // followed by a valid history partition at `boundary`.
        let mut stream_a = Vec::new();
        put_header(&mut stream_a, width);
        stream_a[39] |= 1;
        put_plain(&mut stream_a, width, "asmheader", &[]);
        put_name(&mut stream_a, "string-attrib");
        put_int(&mut stream_a, width, REF, -1);
        let evil = b"\x11\x0d\x0bdelta_state\xff\xff";
        stream_a.push(0x07);
        stream_a.push(u8::try_from(evil.len()).unwrap());
        stream_a.extend_from_slice(evil);
        stream_a.push(0x11);
        let boundary = stream_a.len();
        put_name(&mut stream_a, "Begin-of-ASM-History-Data");
        stream_a.push(0x11);
        put_state(&mut stream_a, width, (2, -1, -1, 0), &[(-1, 1)]);
        put_name(&mut stream_a, "End-of-ASM-data");
        stream_a.push(0x11);

        // Stream B: valid headers with an unterminated archived record -> header scan succeeds
        // while RawSabArchive::build rejects!
        let mut stream_b = Vec::new();
        put_header(&mut stream_b, width);
        put_plain(&mut stream_b, width, "asmheader", &[]);
        put_plain(&mut stream_b, width, "point", &[(REF, -1)]);
        put_name(&mut stream_b, "Begin-of-ASM-History-Data");
        stream_b.push(0x11);
        put_state(&mut stream_b, width, (2, -1, -1, 0), &[(2, 1)]);
        put_fields(&mut stream_b, width, "point", &[(REF, -1)]);

        let pool = Arc::new(HistoryArchivePool::new());
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&stream_a, &arena, &DecodePolicy::service()).unwrap();

        // Stream A: both boundaries skip the marker inside the string token and find the one state.
        let found_zero = pool
            .header_index("", "a.smbh", width, 0, &stream_a)
            .expect("boundary 0 header scan skips string payload");
        let found_a = pool
            .header_index("", "a.smbh", width, boundary, &stream_a)
            .expect("boundary header scan succeeds");
        assert_eq!(found_zero.state_count(), 1);
        assert_eq!(found_a.state_count(), 1);
        let built_a = pool
            .get_or_build(
                &ctx,
                &ArchiveIdentity {
                    raw: RawBufferKey::new("", "a.smbh"),
                    width,
                    history_boundary: boundary,
                },
                &stream_a,
                ExecutionAuthority::GlobalCoordinator,
            )
            .unwrap();
        assert!(matches!(built_a, PooledArchiveOutcome::Built(_)));

        // Stream B: boundary 0 header succeeds; RawSabArchive rejects independently!
        assert!(pool
            .header_index("", "b.smbh", width, 0, &stream_b)
            .is_some());
        let built_b = pool
            .get_or_build(
                &ctx,
                &ArchiveIdentity {
                    raw: RawBufferKey::new("", "b.smbh"),
                    width,
                    history_boundary: 0,
                },
                &stream_b,
                ExecutionAuthority::GlobalCoordinator,
            )
            .unwrap();
        assert!(matches!(built_b, PooledArchiveOutcome::Rejected));
        // Header cache remains unaffected by archive rejection.
        assert!(pool
            .header_index("", "b.smbh", width, 0, &stream_b)
            .is_some());
    }

    #[test]
    fn t3_parallel_worker_threads_share_active_pool_and_header_cache_zero_rebuilds() {
        let bytes = DesignScale {
            states: 4,
            bodies: 4,
            faces_per_body: 1,
            updates_per_state: 1,
        }
        .history_smbh();
        let blob = Blob {
            bytes: &bytes,
            stream: "BREP.parallel.smbh",
            width: RefWidth::Eight,
            namespace: None,
            history_boundary: 0,
        };
        let pool = Arc::new(HistoryArchivePool::new());
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();

        with_active_pool(&pool, "member.f3d", || {
            // Prime both RawSabArchive and HistoryHeaderCache on the coordinator thread.
            let prime_ids = crate::history::stored_states::state_ids(&blob).expect("state_ids");
            let prime_same =
                crate::history::stored_states::same_geometry_since(&ctx, &blob, 1).unwrap();
            let stats_after_prime = pool.stats();
            assert_eq!(stats_after_prime.resident_archives, 1);

            // Fan out across 16 parallel tasks using both fork_each_with and Schedule::default().map
            // with explicit active_pool propagation (matching design_v11::states).
            let captured = active_pool();
            let indices: Vec<usize> = (0..16).collect();
            let forks = ctx.fork_each_with(
                cadmpeg_core::decode::ForkOptions {
                    workers: 8,
                    max_inflight_weight: None,
                },
                &indices,
                |_| 1,
                |local, _| {
                    with_optional_active_pool(captured.as_ref(), || {
                        let same =
                            crate::history::stored_states::same_geometry_since(local, &blob, 1)
                                .ok()?;
                        Some(same)
                    })
                },
            );
            assert_eq!(forks.len(), 16);
            for fork in &forks {
                assert_eq!(fork.value, prime_same);
            }
            let mapped = cadmpeg_core::parallelism::Schedule::default().map(16, |_| {
                with_optional_active_pool(captured.as_ref(), || {
                    crate::history::stored_states::state_ids(&blob)
                })
            });
            for ids in mapped {
                assert_eq!(ids.as_ref(), Some(&prime_ids));
            }

            let stats_after = pool.stats();
            assert_eq!(stats_after.resident_archives, 1);
            assert_eq!(stats_after.tier2_rebuilds, 0);
            assert!(
                stats_after.archive_hits >= stats_after_prime.archive_hits + 16,
                "all 16 parallel worker tasks must hit the shared session pool (hits: {} -> {})",
                stats_after_prime.archive_hits,
                stats_after.archive_hits
            );
        });
    }

    #[test]
    fn unpin_raw_evicts_unpinned_tier1_above_cap_and_release_raw_respects_pins() {
        let bytes = DesignScale {
            states: 4,
            bodies: 4,
            faces_per_body: 1,
            updates_per_state: 1,
        }
        .history_smbh();
        let entry_len = u64_from_index(bytes.len());
        // Total budget comfortably fits 4 entries + Tier-2 archive, while
        // unpinned Tier-1 cap only allows 1 unpinned raw entry at a time.
        let pool = Arc::new(HistoryArchivePool::with_budget_and_unpinned_cap(
            entry_len * 16,
            entry_len,
        ));
        let k0 = RawBufferKey::new("", "BREP.0.smbh");
        let k1 = RawBufferKey::new("", "BREP.1.smbh");
        let k2 = RawBufferKey::new("", "BREP.2.smbh");

        // Build a Tier-2 archive for k0 to verify Tier-1 eviction preserves Tier-2 metadata.
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
        let identity0 = ArchiveIdentity {
            raw: k0.clone(),
            width: RefWidth::Eight,
            history_boundary: 0,
        };
        let built0 = pool
            .get_or_build(
                &ctx,
                &identity0,
                &bytes,
                ExecutionAuthority::GlobalCoordinator,
            )
            .unwrap();
        assert!(matches!(built0, PooledArchiveOutcome::Built(_)));
        drop(built0);
        assert_eq!(pool.stats().resident_archives, 1);

        // Pin k0, k1, k2 concurrently.
        let lease0 = pool
            .lease_raw_bytes(k0.clone(), ExecutionAuthority::GlobalCoordinator, || {
                Ok(Arc::from(bytes.as_slice()))
            })
            .unwrap();
        let lease1 = pool
            .lease_raw_bytes(k1.clone(), ExecutionAuthority::GlobalCoordinator, || {
                Ok(Arc::from(bytes.as_slice()))
            })
            .unwrap();
        let lease2 = pool
            .lease_raw_bytes(k2.clone(), ExecutionAuthority::GlobalCoordinator, || {
                Ok(Arc::from(bytes.as_slice()))
            })
            .unwrap();
        assert_eq!(pool.stats().resident_raw_buffers, 3);
        // release_raw_if_unpinned must NOT evict pinned buffers.
        assert!(!pool.release_raw_if_unpinned(&k0));
        assert!(pool.is_raw_resident(&k0));

        // Dropping lease0 leaves 1 unpinned buffer (within cap); dropping lease1
        // pushes unpinned bytes to 2 * entry_len > cap, so LRU (k0) evicts immediately
        // while pinned k2 and Tier-2 archive remain resident!
        drop(lease0);
        assert!(pool.is_raw_resident(&k0));
        drop(lease1);
        assert!(
            !pool.is_raw_resident(&k0),
            "oldest unpinned Tier-1 raw buffer must be evicted on unpin_raw"
        );
        assert!(pool.is_raw_resident(&k1));
        assert!(pool.is_raw_resident(&k2));
        assert_eq!(
            pool.stats().resident_archives,
            1,
            "Tier-2 archive metadata must remain resident across Tier-1 unpinned eviction"
        );

        // Explicit release_raw_if_unpinned evicts unpinned k1 immediately, skips pinned k2.
        assert!(pool.release_raw_if_unpinned(&k1));
        assert!(!pool.is_raw_resident(&k1));
        assert!(!pool.release_raw_if_unpinned(&k2));
        drop(lease2);
        assert!(pool.is_raw_resident(&k2));
        assert!(pool.release_raw_if_unpinned(&k2));
        assert!(!pool.is_raw_resident(&k2));
    }

    #[test]
    fn demote_raw_after_bind_evicts_consumed_before_unconsumed_buffers() {
        let bytes = DesignScale {
            states: 4,
            bodies: 4,
            faces_per_body: 1,
            updates_per_state: 1,
        }
        .history_smbh();
        let entry_len = u64_from_index(bytes.len());
        let k0 = RawBufferKey::new("", "BREP.0.smbh");
        let k1 = RawBufferKey::new("", "BREP.1.smbh");
        let k2 = RawBufferKey::new("", "BREP.2.smbh");
        let k3 = RawBufferKey::new("", "BREP.3.smbh");

        // Unpinned Tier-1 cap holds 2 entries; k2 is accessed last (highest
        // last_used) yet demoted before unpinning, so k2 must evict before k0/k1.
        let pool = Arc::new(HistoryArchivePool::with_budget_and_unpinned_cap(
            entry_len * 16,
            entry_len * 2,
        ));
        assert!(pool.cache_raw_bytes(k0.clone(), Arc::from(bytes.as_slice())));
        assert!(pool.cache_raw_bytes(k1.clone(), Arc::from(bytes.as_slice())));
        let lease2 = pool
            .lease_raw_bytes(k2.clone(), ExecutionAuthority::GlobalCoordinator, || {
                Ok(Arc::from(bytes.as_slice()))
            })
            .unwrap();
        pool.demote_raw_after_bind(&k2);
        assert!(pool.is_raw_resident(&k0));
        assert!(pool.is_raw_resident(&k1));
        assert!(pool.is_raw_resident(&k2));
        drop(lease2);
        assert!(pool.is_raw_resident(&k0));
        assert!(pool.is_raw_resident(&k1));
        assert!(!pool.is_raw_resident(&k2));

        // Under ledger budget pressure (evict_for), demoted k1 (newer last_used)
        // must evict before unconsumed k0 (older last_used).
        let tight = Arc::new(HistoryArchivePool::with_budget_and_unpinned_cap(
            entry_len * 2,
            entry_len * 4,
        ));
        assert!(tight.cache_raw_bytes(k0.clone(), Arc::from(bytes.as_slice())));
        assert!(tight.cache_raw_bytes(k1.clone(), Arc::from(bytes.as_slice())));
        let _ = tight.get_raw_bytes(&k1);
        tight.demote_raw_after_bind(&k1);
        assert!(tight.cache_raw_bytes(k3.clone(), Arc::from(bytes.as_slice())));
        assert!(tight.is_raw_resident(&k0));
        assert!(!tight.is_raw_resident(&k1));
        assert!(tight.is_raw_resident(&k3));
    }

    #[test]
    fn header_index_lock_free_concurrent_scan_parity() {
        let bytes = DesignScale {
            states: 8,
            bodies: 8,
            faces_per_body: 2,
            updates_per_state: 1,
        }
        .history_smbh();
        let expected_zero =
            HistoryHeaderIndex::read(&bytes, RefWidth::Eight, 0).expect("boundary 0 header index");
        let pool = Arc::new(HistoryArchivePool::new());
        let results: Vec<_> = cadmpeg_core::parallelism::Schedule::at_once(8).map(16, |idx| {
            let stream = if idx % 2 == 0 {
                "BREP.shared.smbh"
            } else {
                "BREP.other.smbh"
            };
            let zero = pool.header_index("member.f3d", stream, RefWidth::Eight, 0, &bytes);
            let missing =
                pool.header_index("member.f3d", stream, RefWidth::Eight, bytes.len(), &bytes);
            (zero, missing)
        });
        for (zero, missing) in results {
            assert_eq!(zero.as_ref(), Some(&expected_zero));
            assert!(missing.is_none());
        }
    }

    #[test]
    fn trim_unpinned_tier2_evicts_lru_and_preserves_pinned_and_recent() {
        let bytes = DesignScale {
            states: 4,
            bodies: 4,
            faces_per_body: 1,
            updates_per_state: 1,
        }
        .history_smbh();
        let pool = Arc::new(HistoryArchivePool::new());
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
        let build = |name: &str| {
            let identity = ArchiveIdentity {
                raw: RawBufferKey::new("", name),
                width: RefWidth::Eight,
                history_boundary: 0,
            };
            let PooledArchiveOutcome::Built(lease) = pool
                .get_or_build(
                    &ctx,
                    &identity,
                    &bytes,
                    ExecutionAuthority::GlobalCoordinator,
                )
                .unwrap()
            else {
                panic!("expected built archive for {name}");
            };
            lease
        };

        let lease0 = build("BREP.0.smbh");
        let lease1 = build("BREP.1.smbh");
        let lease2 = build("BREP.2.smbh");
        let k0 = lease0.key();
        let k1 = lease1.key();
        let k2 = lease2.key();
        let one_bytes = lease0.archive().resident_bytes();
        assert_eq!(pool.unpinned_tier2_bytes(), 0);
        // Keep lease0 pinned while unpinning lease1 (older) and lease2 (newer).
        drop(lease1);
        drop(lease2);
        assert_eq!(pool.unpinned_tier2_bytes(), one_bytes * 2);

        // Trim down to one unpinned archive: k1 (oldest unpinned) evicts, k2 and pinned k0 survive.
        let freed = pool.trim_unpinned_tier2(one_bytes);
        assert_eq!(freed, one_bytes);
        assert_eq!(pool.unpinned_tier2_bytes(), one_bytes);
        assert!(pool.evicted_receipt(k0).is_none());
        assert!(pool.evicted_receipt(k1).is_some());
        assert!(pool.evicted_receipt(k2).is_none());
        assert_eq!(pool.stats().tier2_evictions, 1);

        // Re-trimming when already under cap is an O(1) no-op.
        assert_eq!(pool.trim_unpinned_tier2(one_bytes), 0);
        drop(lease0);
        assert_eq!(pool.unpinned_tier2_bytes(), one_bytes * 2);
        assert_eq!(pool.trim_unpinned_tier2(0), one_bytes * 2);
        assert_eq!(pool.unpinned_tier2_bytes(), 0);
        assert!(pool.evicted_receipt(k0).is_some());
        assert!(pool.evicted_receipt(k2).is_some());
    }

    #[test]
    fn evict_unpinned_to_fit_evicts_tier1_before_tier2_and_skips_when_under_budget() {
        let bytes = DesignScale {
            states: 4,
            bodies: 4,
            faces_per_body: 1,
            updates_per_state: 1,
        }
        .history_smbh();
        let raw_len = u64_from_index(bytes.len());
        let pool = Arc::new(HistoryArchivePool::new());
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
        let k_raw = RawBufferKey::new("", "BREP.raw.smbh");
        let k_arch = RawBufferKey::new("", "BREP.arch.smbh");
        assert!(pool.cache_raw_bytes(k_raw.clone(), Arc::from(bytes.as_slice())));
        let arch_key = {
            let PooledArchiveOutcome::Built(lease) = pool
                .get_or_build(
                    &ctx,
                    &ArchiveIdentity {
                        raw: k_arch,
                        width: RefWidth::Eight,
                        history_boundary: 0,
                    },
                    &bytes,
                    ExecutionAuthority::GlobalCoordinator,
                )
                .unwrap()
            else {
                panic!("expected built archive");
            };
            lease.key()
        };
        let arch_bytes = pool.unpinned_tier2_bytes();
        let total_live = pool.stats().ledger_live_bytes;
        assert_eq!(total_live, raw_len + arch_bytes);

        // Requesting bytes that already fit is a no-op.
        let room = DEFAULT_POOL_BUDGET_BYTES - total_live;
        assert_eq!(pool.evict_unpinned_to_fit(room), 0);
        assert!(pool.is_raw_resident(&k_raw));
        assert!(pool.evicted_receipt(arch_key).is_none());

        // Requesting enough bytes to require evicting Tier 1 only leaves Tier 2 resident.
        let freed_t1 = pool.evict_unpinned_to_fit(room + 1);
        assert_eq!(freed_t1, raw_len);
        assert!(!pool.is_raw_resident(&k_raw));
        assert!(pool.evicted_receipt(arch_key).is_none());

        // Requesting more than fits even without Tier 1 also evicts Tier 2.
        let freed_t2 = pool.evict_unpinned_to_fit(DEFAULT_POOL_BUDGET_BYTES);
        assert_eq!(freed_t2, arch_bytes);
        assert!(pool.evicted_receipt(arch_key).is_some());
        assert_eq!(pool.unpinned_tier1_bytes(), 0);
        assert_eq!(pool.unpinned_tier2_bytes(), 0);
        assert_eq!(pool.evictable_bytes(), 0);
        assert_eq!(pool.pinned_bytes(), 0);
        assert_eq!(pool.stats().ledger_live_bytes, 0);
    }

    #[test]
    fn concurrent_read_lock_hits_keep_unpinned_accounting_exact() {
        let bytes = DesignScale {
            states: 4,
            bodies: 4,
            faces_per_body: 1,
            updates_per_state: 1,
        }
        .history_smbh();
        let raw_len = u64_from_index(bytes.len());
        let pool = Arc::new(HistoryArchivePool::new());
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
        let raw_key = RawBufferKey::new("", "BREP.concurrent.smbh");
        let identity = ArchiveIdentity {
            raw: raw_key.clone(),
            width: RefWidth::Eight,
            history_boundary: 0,
        };
        assert!(pool.cache_raw_bytes(raw_key.clone(), Arc::from(bytes.as_slice())));
        let arch_bytes = {
            let PooledArchiveOutcome::Built(lease) = pool
                .get_or_build(
                    &ctx,
                    &identity,
                    &bytes,
                    ExecutionAuthority::GlobalCoordinator,
                )
                .unwrap()
            else {
                panic!("expected built archive");
            };
            lease.archive().resident_bytes()
        };
        assert_eq!(pool.unpinned_tier1_bytes(), raw_len);
        assert_eq!(pool.unpinned_tier2_bytes(), arch_bytes);
        assert_eq!(pool.evictable_bytes(), raw_len + arch_bytes);
        assert_eq!(pool.pinned_bytes(), 0);

        let before = pool.stats();
        let outcomes: Vec<bool> = cadmpeg_core::parallelism::Schedule::at_once(8).map(32, |_| {
            let local_arena = DecodeArena::new();
            let (local_ctx, _) =
                DecodeContext::from_root_bytes(&bytes, &local_arena, &DecodePolicy::service())
                    .unwrap();
            let raw_lease = pool
                .lease_raw_bytes(
                    raw_key.clone(),
                    ExecutionAuthority::GlobalCoordinator,
                    || panic!("expected Tier-1 cache hit"),
                )
                .unwrap();
            let got = pool.get_raw_bytes(&raw_key).expect("resident raw");
            let PooledArchiveOutcome::Built(arch_lease) = pool
                .get_or_build(
                    &local_ctx,
                    &identity,
                    &raw_lease,
                    ExecutionAuthority::GlobalCoordinator,
                )
                .unwrap()
            else {
                panic!("expected Tier-2 cache hit");
            };
            let ok = got.len() == raw_lease.len() && arch_lease.archive().resident_bytes() > 0;
            drop(arch_lease);
            drop(raw_lease);
            ok
        });
        assert!(outcomes.into_iter().all(|ok| ok));
        let after = pool.stats();
        assert_eq!(after.raw_hits, before.raw_hits + 64);
        assert_eq!(after.archive_hits, before.archive_hits + 32);
        assert_eq!(after.tier2_rebuilds, 0);
        assert_eq!(pool.unpinned_tier1_bytes(), raw_len);
        assert_eq!(pool.unpinned_tier2_bytes(), arch_bytes);
        assert_eq!(pool.evictable_bytes(), raw_len + arch_bytes);
        assert_eq!(pool.pinned_bytes(), 0);
    }
}
