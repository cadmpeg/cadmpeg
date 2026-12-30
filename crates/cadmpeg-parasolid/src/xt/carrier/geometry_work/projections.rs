// SPDX-License-Identifier: Apache-2.0
//! Share exact surface projections across reads of a site.

use std::cell::RefCell;
use std::collections::hash_map::Entry as MapEntry;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeTrace, ResourceLimit, WorkBudget};
use cadmpeg_ir::eval::nurbs_projection::SupportFeet;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::FinitePoint2;

use crate::xt::emitted::replay_solves::CompactInputKey;
use crate::xt::flight::{evict_oldest_until, lock, run_recorded_flight, Claim, Flight, Flights};

fn read_lock<T>(rw: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    rw.read().unwrap_or_else(PoisonError::into_inner)
}

fn write_lock<T>(rw: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    rw.write().unwrap_or_else(PoisonError::into_inner)
}

// resource-cap: MAX_SHARED_PROJECTION_BYTES = N
const MAX_SHARED_PROJECTION_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Query {
    point: [u64; 3],
    seed: Option<[u64; 2]>,
    tolerance: u64,
    allowance: Option<usize>,
}

#[derive(Clone)]
struct Entry {
    value: Option<FinitePoint2>,
    work: usize,
    exhausted: bool,
    trace: Arc<DecodeTrace>,
}

#[derive(Default)]
struct Surface {
    entries: RwLock<HashMap<Query, Entry, FastBuildHasher>>,
    running: Mutex<Flights<Query, Entry>>,
    bytes: u64,
    used: AtomicU64,
}

#[derive(Default)]
struct Store {
    surfaces: HashMap<CompactInputKey, Surface, FastBuildHasher>,
    bytes: u64,
    generation: u64,
    /// Oldest state still decoding. Zero means no state is pinned, so eviction
    /// uses `generation` alone.
    min_active: u64,
    exhausted: Option<u64>,
}

impl Store {
    fn make_room(&mut self, bytes: u64) -> bool {
        let Some(limit) = MAX_SHARED_PROJECTION_BYTES.checked_sub(bytes) else {
            return false;
        };
        if self.bytes <= limit {
            return true;
        }
        if self.exhausted == Some(self.generation) {
            return false;
        }
        let evict_before = if self.min_active != 0 {
            self.min_active.min(self.generation)
        } else {
            self.generation
        };
        let mut evictable = self
            .surfaces
            .iter()
            .filter(|(_, surface)| {
                lock(&surface.running).is_empty()
                    && surface.used.load(Ordering::Relaxed) < evict_before
            })
            .map(|(&key, surface)| (surface.used.load(Ordering::Relaxed), key))
            .collect::<Vec<_>>();
        evictable.sort_unstable_by_key(|(used, _)| std::cmp::Reverse(*used));
        let mut state = (&mut self.surfaces, &mut self.bytes, &mut evictable);
        evict_oldest_until(
            &mut state,
            self.generation,
            &mut self.exhausted,
            &[evict_before],
            |(_, bytes, _)| **bytes > limit,
            |(_, _, evictable), bound| {
                evictable
                    .last()
                    .map(|(used, _)| *used)
                    .filter(|&used| used < bound)
            },
            |(surfaces, bytes, evictable), oldest| {
                while let Some((_, key)) = evictable.pop_if(|(used, _)| *used == oldest) {
                    if let Some(surface) = surfaces.remove(&key) {
                        **bytes -= surface.bytes;
                    }
                }
            },
        )
    }

    fn start(&mut self, key: CompactInputKey, query: Query) -> Lookup {
        let generation = self.generation;
        let surface = match self.surfaces.entry(key) {
            MapEntry::Occupied(entry) => {
                let surface = entry.into_mut();
                if surface.used.load(Ordering::Relaxed) != generation {
                    surface.used.store(generation, Ordering::Relaxed);
                }
                surface
            }
            MapEntry::Vacant(_) => {
                let Some(bytes) =
                    u64_from_index(std::mem::size_of::<CompactInputKey>()).checked_add(256)
                else {
                    return Lookup::Direct;
                };
                if !self.make_room(bytes) {
                    return Lookup::Direct;
                }
                // `make_room` may evict other entries; re-insert cleanly.
                if self.surfaces.try_reserve(1).is_err() {
                    return Lookup::Direct;
                }
                self.bytes += bytes;
                self.surfaces.entry(key).or_insert_with(|| Surface {
                    bytes,
                    used: AtomicU64::new(generation),
                    ..Surface::default()
                })
            }
        };
        match surface
            .running
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .claim(query)
        {
            Claim::Run(flight) => Lookup::Run(flight, key),
            Claim::Wait(flight) => Lookup::Wait(flight),
            Claim::Direct => Lookup::Direct,
        }
    }

    fn start_or_hit(
        &mut self,
        key: CompactInputKey,
        query: Query,
        completed: Query,
        remaining: usize,
    ) -> Lookup {
        if let Some(surface) = self.surfaces.get_mut(&key) {
            let generation = self.generation;
            if surface.used.load(Ordering::Relaxed) != generation {
                surface.used.store(generation, Ordering::Relaxed);
            }
            let entries = surface
                .entries
                .get_mut()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(entry) = entries
                .get(&query)
                .or_else(|| {
                    entries
                        .get(&completed)
                        .filter(|entry| entry.work <= remaining)
                })
                .cloned()
            {
                return Lookup::Hit(entry);
            }
        }
        self.start(key, completed)
    }
}

enum Lookup {
    Hit(Entry),
    Wait(Arc<Flight<Entry>>),
    Run(Arc<Flight<Entry>>, CompactInputKey),
    Direct,
}

/// Exact projections shared by one site's current and stored states.
#[derive(Default)]
pub struct Projections {
    feet: Arc<SupportFeet>,
    store: RwLock<Store>,
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<Projections>>> = const { RefCell::new(None) };
}

struct Scope(Option<Arc<Projections>>);

impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.with(|current| *current.borrow_mut() = self.0.take());
    }
}

impl Projections {
    pub(crate) fn current() -> Option<Arc<Self>> {
        CURRENT.with(|current| current.borrow().clone())
    }

    pub(crate) fn scoped<T>(shared: Option<&Arc<Self>>, run: impl FnOnce() -> T) -> T {
        match shared {
            Some(projections) => projections.scope(run),
            None => run(),
        }
    }

    pub(crate) fn next_state(&self) {
        let mut store = write_lock(&self.store);
        if let Some(next) = store.generation.checked_add(1) {
            store.generation = next;
        }
    }

    pub(crate) fn set_min_active(&self, min_active: u64) {
        let mut store = write_lock(&self.store);
        if store.min_active != min_active {
            store.min_active = min_active;
            store.exhausted = None;
        }
    }

    /// Use these projections for carrier evaluations made by `run` on this thread.
    pub fn scope<T>(self: &Arc<Self>, run: impl FnOnce() -> T) -> T {
        let previous = CURRENT.with(|current| current.replace(Some(Arc::clone(self))));
        let _scope = Scope(previous);
        self.feet.scope(run)
    }
}

pub(in crate::xt::carrier) fn solve(
    ctx: &DecodeContext<'_>,
    surface: &NurbsSurface,
    point: Point3,
    seed: Option<Point2>,
    tolerance: f64,
    budget: &WorkBudget,
    run: impl FnOnce(&WorkBudget) -> Result<Option<FinitePoint2>, ResourceLimit>,
) -> Result<Option<FinitePoint2>, ResourceLimit> {
    let Some(shared) = Projections::current() else {
        return run(budget);
    };
    if budget.exhausted() || budget.remaining() == 0 {
        return run(budget);
    }
    let Some(key) = CompactInputKey::from_nurbs_surface(surface) else {
        return run(budget);
    };
    let remaining = budget.remaining();
    let query = Query {
        point: [point.x.to_bits(), point.y.to_bits(), point.z.to_bits()],
        seed: seed.map(|seed| [seed.u.to_bits(), seed.v.to_bits()]),
        tolerance: tolerance.to_bits(),
        allowance: Some(remaining),
    };
    let completed = Query {
        allowance: None,
        ..query
    };
    let lookup = {
        let store = read_lock(&shared.store);
        let generation = store.generation;
        if let Some(surface) = store.surfaces.get(&key) {
            if surface.used.load(Ordering::Relaxed) != generation {
                surface.used.store(generation, Ordering::Relaxed);
            }
            let entries = read_lock(&surface.entries);
            if let Some(entry) = entries
                .get(&query)
                .or_else(|| {
                    entries
                        .get(&completed)
                        .filter(|entry| entry.work <= remaining)
                })
                .cloned()
            {
                Some(Lookup::Hit(entry))
            } else {
                drop(entries);
                match lock(&surface.running).claim(completed) {
                    Claim::Run(flight) => Some(Lookup::Run(flight, key)),
                    Claim::Wait(flight) => Some(Lookup::Wait(flight)),
                    Claim::Direct => Some(Lookup::Direct),
                }
            }
        } else {
            None
        }
    };
    let lookup = lookup.unwrap_or_else(|| {
        write_lock(&shared.store).start_or_hit(key, query, completed, remaining)
    });
    let (flight, surface) = match lookup {
        Lookup::Hit(entry) => {
            if replay(ctx, budget, &entry) {
                return Ok(entry.value);
            }
            return run(budget);
        }
        Lookup::Wait(flight) => {
            if let Some(entry) = flight.wait() {
                if !entry.exhausted && replay(ctx, budget, &entry) {
                    return Ok(entry.value);
                }
            }
            return run(budget);
        }
        Lookup::Run(flight, surface) => (flight, surface),
        Lookup::Direct => return run(budget),
    };
    let before = budget.consumed();
    let tracking = budget.charging_slice(budget.remaining());
    let result = run_recorded_flight(
        ctx,
        flight,
        || {
            if let Some(surface) = read_lock(&shared.store).surfaces.get(&surface) {
                lock(&surface.running).release(&completed);
            }
        },
        || run(&tracking),
        |value, trace| {
            let work = budget.consumed().checked_sub(before)?;
            let exhausted = tracking.exhausted();
            let entry_bytes = trace.retained_bytes_estimate().checked_add(256)?;
            let entry = Entry {
                value: *value,
                work,
                exhausted,
                trace,
            };
            let mut store = write_lock(&shared.store);
            if store.make_room(entry_bytes) {
                if let Some(surface) = store.surfaces.get_mut(&key) {
                    let query = if exhausted { query } else { completed };
                    let entries = surface
                        .entries
                        .get_mut()
                        .unwrap_or_else(PoisonError::into_inner);
                    if !entries.contains_key(&query) && entries.try_reserve(1).is_ok() {
                        entries.insert(query, entry.clone());
                        surface.bytes += entry_bytes;
                        store.bytes += entry_bytes;
                    }
                }
            }
            Some(entry)
        },
    );
    if tracking.exhausted() {
        budget.exhaust();
    }
    result
}

fn replay(ctx: &DecodeContext<'_>, budget: &WorkBudget, entry: &Entry) -> bool {
    if entry.work > budget.remaining()
        || !ctx.accept_trace(&entry.trace)
        || !budget.charge_by(entry.work)
    {
        return false;
    }
    if entry.exhausted {
        budget.exhaust();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_test_support::model::unit_square_surface;
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn full_generation_releases_cold_surfaces_on_the_next_state() {
        let mut store = Store::default();
        let key = CompactInputKey::from_word_for_test(1);
        store.surfaces.insert(
            key,
            Surface {
                bytes: MAX_SHARED_PROJECTION_BYTES,
                ..Surface::default()
            },
        );
        store.bytes = MAX_SHARED_PROJECTION_BYTES;
        assert!(!store.make_room(1));
        store.generation += 1;
        assert!(store.make_room(1));
        assert!(store.surfaces.is_empty());
        assert_eq!(store.bytes, 0);
    }

    #[test]
    fn eviction_skips_a_cold_surface_with_an_unfinished_projection() {
        let mut store = Store::default();
        let query = Query {
            point: [0; 3],
            seed: None,
            tolerance: 0,
            allowance: Some(1),
        };
        let Lookup::Run(_, key) = store.start(CompactInputKey::from_word_for_test(1), query) else {
            panic!("expected to start a projection");
        };
        store.generation += 1;
        assert!(!store.make_room(MAX_SHARED_PROJECTION_BYTES));
        assert!(!lock(&store.surfaces[&key].running).is_empty());
        lock(&store.surfaces.get_mut(&key).unwrap().running).release(&query);
        store.generation += 1;
        assert!(store.make_room(MAX_SHARED_PROJECTION_BYTES));
        assert!(store.surfaces.is_empty());
    }

    #[test]
    fn an_older_active_generation_survives_a_full_newer_generation() {
        let mut store = Store::default();
        let older = CompactInputKey::from_word_for_test(1);
        store.generation = 1;
        store.min_active = 1;
        store.surfaces.insert(
            older,
            Surface {
                bytes: MAX_SHARED_PROJECTION_BYTES / 2,
                used: AtomicU64::new(1),
                ..Surface::default()
            },
        );
        store.generation = 2;
        store.surfaces.insert(
            CompactInputKey::from_word_for_test(2),
            Surface {
                bytes: MAX_SHARED_PROJECTION_BYTES / 2,
                used: AtomicU64::new(2),
                ..Surface::default()
            },
        );
        store.bytes = MAX_SHARED_PROJECTION_BYTES;
        assert!(!store.make_room(1));
        assert!(store.surfaces.contains_key(&older));
    }

    #[test]
    fn completed_projections_share_work_across_sufficient_allowances() {
        crate::test_support::with_decode_context(|ctx| {
            let shared = Arc::new(Projections::default());
            let surface = unit_square_surface();
            let calls = Cell::new(0);
            shared.scope(|| {
                for (point, limit) in [
                    (Point3::new(0.2, 0.3, 0.0), 100),
                    (Point3::new(0.2, 0.3, 0.0), 100),
                    (Point3::new(0.4, 0.3, 0.0), 100),
                    (Point3::new(0.2, 0.3, 0.0), 101),
                    (Point3::new(0.2, 0.3, 0.0), 5),
                ] {
                    let budget = WorkBudget::new(limit);
                    let result = solve(ctx, &surface, point, None, 0.01, &budget, |work| {
                        calls.set(calls.get() + 1);
                        assert!(work.charge_by(5));
                        Ok(FinitePoint2::new(Point2::new(point.x, point.y)))
                    })
                    .unwrap();
                    assert_eq!(result.unwrap().get(), Point2::new(point.x, point.y));
                    assert_eq!(budget.consumed(), 5);
                }
            });
            assert_eq!(calls.get(), 2);
            let store = read_lock(&shared.store);
            assert_eq!(store.surfaces.len(), 1);
            assert_eq!(
                read_lock(&store.surfaces.values().next().unwrap().entries).len(),
                2
            );
        });
    }

    #[test]
    fn an_exhausted_search_only_replays_at_its_own_allowance() {
        crate::test_support::with_decode_context(|ctx| {
            let shared = Arc::new(Projections::default());
            let surface = unit_square_surface();
            let point = Point3::new(0.2, 0.3, 0.0);
            let calls = Cell::new(0);
            shared.scope(|| {
                for limit in [4, 8, 3, 4, 5] {
                    let parent = WorkBudget::new(10);
                    let slice = parent.charging_slice(limit);
                    let result = solve(ctx, &surface, point, None, 0.01, &slice, |work| {
                        calls.set(calls.get() + 1);
                        assert!(work.charge_by(2));
                        Ok(if work.charge_by(3) {
                            FinitePoint2::new(Point2::new(point.x, point.y))
                        } else {
                            None
                        })
                    })
                    .unwrap();
                    assert_eq!(result.is_some(), limit >= 5);
                    assert_eq!(slice.exhausted(), limit < 5);
                    assert_eq!(parent.consumed(), if limit >= 5 { 5 } else { 2 });
                }
            });
            assert_eq!(calls.get(), 3);
        });
    }

    #[test]
    fn forked_rail_reads_share_the_state_projection_and_keep_item_order() {
        use crate::xt::emitted::replay_solves::ReplaySolves;

        crate::test_support::with_decode_context(|ctx| {
            let solves = ReplaySolves::default();
            let surface = unit_square_surface();
            let point = Point3::new(0.2, 0.3, 0.0);
            let budget = WorkBudget::new(100);
            let expected = solves
                .with_projections(|| {
                    solve(ctx, &surface, point, None, 0.01, &budget, |work| {
                        assert!(work.charge_by(5));
                        Ok(FinitePoint2::new(Point2::new(point.x, point.y)))
                    })
                })
                .unwrap();
            let starts = ReplaySolves::rail_starts(Some(&solves), ctx, 2, &[1, 0], |ctx, start| {
                let budget = WorkBudget::new(100);
                let value = solve(ctx, &surface, point, None, 0.01, &budget, |_| {
                    panic!("the state already projected this point")
                })?;
                assert_eq!(value, expected);
                assert_eq!(budget.consumed(), 5);
                Ok(Some(*start))
            })
            .unwrap();
            assert_eq!(starts, [Some(1), Some(0)]);
        });
    }

    #[test]
    fn concurrent_identical_queries_share_the_result_and_charge_each_caller() {
        let shared = Arc::new(Projections::default());
        let calls = AtomicUsize::new(0);
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for _ in 0..2 {
                let shared = &shared;
                let calls = &calls;
                let start = &start;
                scope.spawn(move || {
                    crate::test_support::with_decode_context(|ctx| {
                        let surface = unit_square_surface();
                        let budget = WorkBudget::new(100);
                        start.wait();
                        let value = shared
                            .scope(|| {
                                solve(
                                    ctx,
                                    &surface,
                                    Point3::new(0.2, 0.3, 0.0),
                                    None,
                                    0.01,
                                    &budget,
                                    |work| {
                                        calls.fetch_add(1, Ordering::SeqCst);
                                        assert!(work.charge_by(5));
                                        Ok(FinitePoint2::new(Point2::new(0.2, 0.3)))
                                    },
                                )
                            })
                            .unwrap();
                        assert_eq!(value.unwrap().get(), Point2::new(0.2, 0.3));
                        assert_eq!(budget.consumed(), 5);
                    });
                });
            }
        });
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn an_exhausted_parent_is_not_charged_for_a_zero_work_result() {
        crate::test_support::with_decode_context(|ctx| {
            let shared = Arc::new(Projections::default());
            let surface = unit_square_surface();
            let point = Point3::new(0.2, 0.3, 0.0);
            for _ in 0..2 {
                let parent = WorkBudget::new(0);
                parent.exhaust();
                let slice = parent.charging_slice(100);
                let result = shared
                    .scope(|| {
                        solve(ctx, &surface, point, None, 0.01, &slice, |_| {
                            Ok(FinitePoint2::new(Point2::new(0.2, 0.3)))
                        })
                    })
                    .unwrap();
                assert!(result.is_some());
                assert!(!slice.exhausted());
            }
        });
    }

    #[test]
    fn sharing_preserves_real_projection_charges_to_parent_slices() {
        crate::test_support::with_decode_context(|ctx| {
            let shared = Arc::new(Projections::default());
            let surface = unit_square_surface();
            let point = Point3::new(0.2, 0.3, 0.0);
            for limit in [0, 1, 10, 100, 1_000, 10_000] {
                let run = |budget: &WorkBudget| {
                    super::super::super::nurbs_fit::search_nurbs_surface_parameter(
                        ctx, &surface, point, None, 1.0e-10, budget,
                    )
                    .unwrap()
                };
                let parent = WorkBudget::new(limit + 100);
                let baseline = parent.charging_slice(limit);
                let expected = run(&baseline);
                for _ in 0..2 {
                    let actual_parent = WorkBudget::new(limit + 100);
                    let actual = actual_parent.charging_slice(limit);
                    let value = shared.scope(|| run(&actual));
                    assert_eq!(value, expected);
                    assert_eq!(actual.consumed(), baseline.consumed());
                    assert_eq!(actual.exhausted(), baseline.exhausted());
                    assert_eq!(actual_parent.consumed(), parent.consumed());
                    assert_eq!(actual_parent.exhausted(), parent.exhausted());
                }
            }
        });
    }

    #[test]
    fn sharing_reexecutes_when_the_decode_limit_changes() {
        let shared = Arc::new(Projections::default());
        let surface = unit_square_surface();
        let point = Point3::new(0.2, 0.3, 0.0);
        crate::test_support::with_decode_context(|ctx| {
            let budget = WorkBudget::new(100);
            let result = shared.scope(|| {
                solve(ctx, &surface, point, None, 0.01, &budget, |_| {
                    let _depth = ctx.enter_nested_limit("projection test")?;
                    Ok(FinitePoint2::new(Point2::new(0.2, 0.3)))
                })
            });
            assert!(result.unwrap().is_some());
        });
        cadmpeg_core::decode::test_support::with_decode_context_over(
            &[],
            |policy| {
                policy.limits.max_recursion_depth = 0;
            },
            |ctx| {
                let budget = WorkBudget::new(100);
                let result = shared.scope(|| {
                    solve(ctx, &surface, point, None, 0.01, &budget, |_| {
                        let _depth = ctx.enter_nested_limit("projection test")?;
                        Ok(FinitePoint2::new(Point2::new(0.2, 0.3)))
                    })
                });
                assert!(result.is_err());
            },
        );
    }

    #[test]
    fn an_exhausted_in_flight_projection_is_never_replayed_to_a_waiter() {
        for waiter_limit in [2usize, 10] {
            let shared = Arc::new(Projections::default());
            let calls = AtomicUsize::new(0);
            let runner_entered = std::sync::Barrier::new(2);
            let point = Point3::new(0.2, 0.3, 0.0);

            let shared_ref = &shared;
            let calls_ref = &calls;
            let entered_ref = &runner_entered;
            std::thread::scope(|scope| {
                let runner = scope.spawn(move || {
                    crate::test_support::with_decode_context(|ctx| {
                        let surface = unit_square_surface();
                        let parent = WorkBudget::new(100);
                        let slice = parent.charging_slice(4);
                        let result = shared_ref
                            .scope(|| {
                                solve(ctx, &surface, point, None, 0.01, &slice, |work| {
                                    calls_ref.fetch_add(1, Ordering::SeqCst);
                                    entered_ref.wait();
                                    let key =
                                        CompactInputKey::from_nurbs_surface(&surface).unwrap();
                                    loop {
                                        let waiting = read_lock(&shared_ref.store)
                                            .surfaces
                                            .get(&key)
                                            .is_some_and(|s| lock(&s.running).has_waiter());
                                        if waiting {
                                            break;
                                        }
                                        std::thread::yield_now();
                                    }
                                    assert!(work.charge_by(2));
                                    assert!(!work.charge_by(3));
                                    Ok(None)
                                })
                            })
                            .unwrap();
                        assert!(result.is_none());
                        assert!(slice.exhausted());
                        assert_eq!(parent.consumed(), 2);
                    });
                });

                let waiter = scope.spawn(move || {
                    crate::test_support::with_decode_context(|ctx| {
                        let surface = unit_square_surface();
                        let parent = WorkBudget::new(100);
                        let slice = parent.charging_slice(waiter_limit);
                        entered_ref.wait();
                        let result = shared_ref
                            .scope(|| {
                                solve(ctx, &surface, point, None, 0.01, &slice, |work| {
                                    calls_ref.fetch_add(1, Ordering::SeqCst);
                                    if work.charge_by(5) {
                                        Ok(FinitePoint2::new(Point2::new(0.2, 0.3)))
                                    } else {
                                        Ok(None)
                                    }
                                })
                            })
                            .unwrap();
                        assert_eq!(result.is_some(), waiter_limit >= 5);
                        assert_eq!(slice.exhausted(), waiter_limit < 5);
                        assert_eq!(parent.consumed(), if waiter_limit >= 5 { 5 } else { 0 });
                    });
                });

                runner.join().unwrap();
                waiter.join().unwrap();
            });

            assert_eq!(calls.load(Ordering::SeqCst), 2);
        }
    }
}
