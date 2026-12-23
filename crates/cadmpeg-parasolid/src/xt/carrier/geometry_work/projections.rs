// SPDX-License-Identifier: Apache-2.0
//! Share exact surface projections across reads of a site.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::ThreadId;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeTrace, ResourceLimit, WorkBudget};
use cadmpeg_ir::eval::nurbs_projection::{SupportFeet, SurfaceKey};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::units::FinitePoint2;

// resource-cap: MAX_SHARED_PROJECTION_BYTES = N
const MAX_SHARED_PROJECTION_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Query {
    point: [u64; 3],
    seed: Option<[u64; 2]>,
    tolerance: u64,
    /// A search that exhausts its slice answers only for that allowance.
    /// A completed search answers for any slice that can pay its work.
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
    entries: HashMap<Query, Entry, FastBuildHasher>,
    running: HashMap<Query, Arc<Flight>, FastBuildHasher>,
    bytes: u64,
    used: u64,
}

struct Flight {
    runner: ThreadId,
    result: Mutex<FlightResult>,
    done: Condvar,
}

enum FlightResult {
    Running,
    Finished(Option<Entry>),
}

#[derive(Default)]
struct Store {
    surfaces: HashMap<Arc<[u64]>, Surface, FastBuildHasher>,
    bytes: u64,
    generation: u64,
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
        let mut evictable = self
            .surfaces
            .iter()
            .filter(|(_, surface)| surface.running.is_empty() && surface.used < self.generation)
            .map(|(key, surface)| (surface.used, Arc::clone(key)))
            .collect::<Vec<_>>();
        evictable.sort_unstable_by_key(|(used, _)| *used);
        let mut evictable = evictable.into_iter().peekable();
        while self.bytes > limit {
            let Some(&(oldest, _)) = evictable.peek() else {
                self.exhausted = Some(self.generation);
                return false;
            };
            while let Some((_, key)) = evictable.next_if(|(used, _)| *used == oldest) {
                if let Some(surface) = self.surfaces.remove(&key) {
                    self.bytes -= surface.bytes;
                }
            }
        }
        true
    }

    fn start(&mut self, words: &[u64], query: Query) -> Lookup {
        if !self.surfaces.contains_key(words) {
            let Some(bytes) = u64_from_index(words.len())
                .checked_mul(8)
                .and_then(|bytes| bytes.checked_add(256))
            else {
                return Lookup::Direct;
            };
            if !self.make_room(bytes) || self.surfaces.try_reserve(1).is_err() {
                return Lookup::Direct;
            }
            self.surfaces.insert(
                Arc::from(words),
                Surface {
                    bytes,
                    used: self.generation,
                    ..Surface::default()
                },
            );
            self.bytes += bytes;
        }
        let Some((key, _)) = self.surfaces.get_key_value(words) else {
            return Lookup::Direct;
        };
        let key = Arc::clone(key);
        let Some(surface) = self.surfaces.get_mut(words) else {
            return Lookup::Direct;
        };
        if surface.running.try_reserve(1).is_err() {
            return Lookup::Direct;
        }
        let flight = Arc::new(Flight {
            runner: std::thread::current().id(),
            result: Mutex::new(FlightResult::Running),
            done: Condvar::new(),
        });
        surface.running.insert(query, Arc::clone(&flight));
        Lookup::Run(flight, key)
    }
}

struct Landing {
    shared: Arc<Projections>,
    surface: Arc<[u64]>,
    query: Query,
    flight: Arc<Flight>,
    result: Option<Entry>,
}

enum Lookup {
    Hit(Entry),
    Wait(Arc<Flight>),
    Run(Arc<Flight>, Arc<[u64]>),
    Direct,
}

impl Drop for Landing {
    fn drop(&mut self) {
        let mut store = self
            .shared
            .store
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(surface) = store.surfaces.get_mut(self.surface.as_ref()) {
            surface.running.remove(&self.query);
        }
        drop(store);
        *self
            .flight
            .result
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = FlightResult::Finished(self.result.take());
        self.flight.done.notify_all();
    }
}

/// Exact projections shared by one site's current and stored states.
#[derive(Default)]
pub struct Projections {
    feet: Arc<SupportFeet>,
    store: Mutex<Store>,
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

    /// Carry both projection caches across a decode fork, if the host installed them.
    pub(crate) fn scoped<T>(shared: Option<&Arc<Self>>, run: impl FnOnce() -> T) -> T {
        match shared {
            Some(projections) => projections.scope(run),
            None => run(),
        }
    }

    pub(crate) fn next_state(&self) {
        let mut store = self.store.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(next) = store.generation.checked_add(1) {
            store.generation = next;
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
    let Some(key) = SurfaceKey::new(surface) else {
        return run(budget);
    };
    let query = Query {
        point: [point.x.to_bits(), point.y.to_bits(), point.z.to_bits()],
        seed: seed.map(|seed| [seed.u.to_bits(), seed.v.to_bits()]),
        tolerance: tolerance.to_bits(),
        allowance: Some(budget.remaining()),
    };
    let completed = Query {
        allowance: None,
        ..query
    };
    let lookup = {
        let mut store = shared.store.lock().unwrap_or_else(PoisonError::into_inner);
        let generation = store.generation;
        let surface = store.surfaces.get_mut(key.words());
        if let Some(surface) = surface {
            surface.used = generation;
            if let Some(entry) = surface.entries.get(&query).or_else(|| {
                surface
                    .entries
                    .get(&completed)
                    .filter(|entry| entry.work <= budget.remaining())
            }) {
                Lookup::Hit(entry.clone())
            } else if let Some(flight) = surface.running.get(&completed) {
                if flight.runner == std::thread::current().id() {
                    Lookup::Direct
                } else {
                    Lookup::Wait(Arc::clone(flight))
                }
            } else {
                store.start(key.words(), completed)
            }
        } else {
            store.start(key.words(), completed)
        }
    };
    let (flight, surface) = match lookup {
        Lookup::Hit(entry) => {
            if replay(ctx, budget, &entry) {
                return Ok(entry.value);
            }
            return run(budget);
        }
        Lookup::Wait(flight) => {
            let mut result = flight.result.lock().unwrap_or_else(PoisonError::into_inner);
            while matches!(*result, FlightResult::Running) {
                result = flight
                    .done
                    .wait(result)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            if let FlightResult::Finished(Some(entry)) = &*result {
                if !entry.exhausted && replay(ctx, budget, entry) {
                    return Ok(entry.value);
                }
            }
            return run(budget);
        }
        Lookup::Run(flight, surface) => (flight, surface),
        Lookup::Direct => return run(budget),
    };
    let mut landing = Landing {
        shared: Arc::clone(&shared),
        surface,
        query: completed,
        flight,
        result: None,
    };
    let before = budget.consumed();
    let tracking = budget.charging_slice(budget.remaining());
    let (value, trace) = ctx.record_trace(|| run(&tracking));
    let work = budget.consumed().checked_sub(before);
    let exhausted = tracking.exhausted();
    if exhausted {
        budget.exhaust();
    }
    let value = value?;
    if ctx.resource_refusal().is_some() {
        return Ok(value);
    }
    let Some(work) = work else {
        return Ok(value);
    };
    let Some(entry_bytes) = trace.retained_bytes_estimate().checked_add(256) else {
        return Ok(value);
    };
    let entry = Entry {
        value,
        work,
        exhausted,
        trace: Arc::new(trace),
    };
    landing.result = Some(entry.clone());
    let mut store = shared.store.lock().unwrap_or_else(PoisonError::into_inner);
    if !store.make_room(entry_bytes) {
        return Ok(value);
    }
    let Some(surface) = store.surfaces.get_mut(key.words()) else {
        drop(store);
        return Ok(value);
    };
    let query = if exhausted { query } else { completed };
    if !surface.entries.contains_key(&query) && surface.entries.try_reserve(1).is_ok() {
        surface.entries.insert(query, entry);
        surface.bytes += entry_bytes;
        store.bytes += entry_bytes;
    }
    drop(store);
    Ok(value)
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
    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn surface() -> NurbsSurface {
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                    vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                ],
                None,
            ),
            false,
        )
        .unwrap()
    }

    #[test]
    fn full_generation_releases_cold_surfaces_on_the_next_state() {
        let mut store = Store::default();
        let key: Arc<[u64]> = Arc::from([1]);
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
        let Lookup::Run(_, key) = store.start(&[1], query) else {
            panic!("expected to start a projection");
        };
        store.generation += 1;
        assert!(!store.make_room(MAX_SHARED_PROJECTION_BYTES));
        assert!(store.surfaces[&key].running.contains_key(&query));
        store.surfaces.get_mut(&key).unwrap().running.remove(&query);
        store.generation += 1;
        assert!(store.make_room(MAX_SHARED_PROJECTION_BYTES));
        assert!(store.surfaces.is_empty());
    }

    #[test]
    fn completed_projections_share_work_across_sufficient_allowances() {
        crate::test_support::with_decode_context(|ctx| {
            let shared = Arc::new(Projections::default());
            let surface = surface();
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
            let store = shared.store.lock().unwrap();
            assert_eq!(store.surfaces.len(), 1);
            assert_eq!(store.surfaces.values().next().unwrap().entries.len(), 2);
        });
    }

    #[test]
    fn an_exhausted_search_only_replays_at_its_own_allowance() {
        crate::test_support::with_decode_context(|ctx| {
            let shared = Arc::new(Projections::default());
            let surface = surface();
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
            let surface = surface();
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
                        let surface = surface();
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
    fn sharing_keeps_real_projection_work_slice_results() {
        crate::test_support::with_decode_context(|ctx| {
            let shared = Arc::new(Projections::default());
            let surface = surface();
            let point = Point3::new(0.2, 0.3, 0.0);
            for limit in [0, 1, 10, 100, 1_000, 10_000] {
                let run = |budget: &WorkBudget| {
                    super::super::super::nurbs_fit::fit_nurbs_surface_parameter(
                        ctx, &surface, point, None, 1.0e-10, budget,
                    )
                    .unwrap()
                };
                let baseline = WorkBudget::new(limit);
                let expected = run(&baseline);
                for _ in 0..2 {
                    let budget = WorkBudget::new(limit);
                    let actual = shared.scope(|| run(&budget));
                    assert_eq!(actual, expected);
                    assert_eq!(budget.consumed(), baseline.consumed());
                    assert_eq!(budget.exhausted(), baseline.exhausted());
                }
            }
        });
    }

    #[test]
    fn sharing_an_exhausted_slice_preserves_its_parent_charge() {
        crate::test_support::with_decode_context(|ctx| {
            let shared = Arc::new(Projections::default());
            let surface = surface();
            let point = Point3::new(0.2, 0.3, 0.0);
            let calls = Cell::new(0);
            for _ in 0..2 {
                let parent = WorkBudget::new(200);
                let slice = parent.charging_slice(100);
                let result = shared
                    .scope(|| {
                        solve(ctx, &surface, point, None, 0.01, &slice, |work| {
                            calls.set(calls.get() + 1);
                            assert!(work.charge_by(5));
                            assert!(!work.charge_by(200));
                            Ok(None)
                        })
                    })
                    .unwrap();
                assert!(result.is_none());
                assert!(slice.exhausted());
                assert_eq!(parent.consumed(), 5);
                assert!(!parent.exhausted());
            }
            assert_eq!(calls.get(), 1);
        });
    }

    #[test]
    fn an_exhausted_parent_is_not_charged_for_a_zero_work_result() {
        crate::test_support::with_decode_context(|ctx| {
            let shared = Arc::new(Projections::default());
            let surface = surface();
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
            let surface = surface();
            let point = Point3::new(0.2, 0.3, 0.0);
            for limit in [0, 1, 10, 100, 1_000, 10_000] {
                let run = |budget: &WorkBudget| {
                    super::super::super::nurbs_fit::fit_nurbs_surface_parameter(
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
        let surface = surface();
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
                        let surface = surface();
                        let parent = WorkBudget::new(100);
                        let slice = parent.charging_slice(4);
                        let result = shared_ref
                            .scope(|| {
                                solve(ctx, &surface, point, None, 0.01, &slice, |work| {
                                    calls_ref.fetch_add(1, Ordering::SeqCst);
                                    entered_ref.wait();
                                    let key = SurfaceKey::new(&surface).unwrap();
                                    loop {
                                        let waiting = {
                                            let store = shared_ref
                                                .store
                                                .lock()
                                                .unwrap_or_else(PoisonError::into_inner);
                                            store
                                                .surfaces
                                                .get(key.words())
                                                .and_then(|s| s.running.values().next())
                                                .is_some_and(|flight| {
                                                    Arc::strong_count(flight) >= 3
                                                })
                                        };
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
                        let surface = surface();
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
