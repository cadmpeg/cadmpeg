// SPDX-License-Identifier: Apache-2.0
//! Share exact surface projections across reads of a site.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::ThreadId;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeTrace, ResourceLimit, WorkBudget};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::units::FinitePoint2;

// resource-cap: MAX_SHARED_PROJECTION_BYTES = N
const MAX_SHARED_PROJECTION_BYTES: u64 = 5 * 1024 * 1024;
// resource-cap: MAX_SURFACE_KEY_WORDS = N
const MAX_SURFACE_KEY_WORDS: usize = 32 * 1024;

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
    entries: HashMap<Query, Entry>,
    running: HashMap<Query, Arc<Flight>>,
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
    surfaces: HashMap<Arc<[u64]>, Surface>,
    bytes: u64,
    full: bool,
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
    store: Mutex<Store>,
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<Projections>>> = const { RefCell::new(None) };
    static KEY_BUFFER: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

struct Scope(Option<Arc<Projections>>);

impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.with(|current| *current.borrow_mut() = self.0.take());
    }
}

impl Projections {
    /// Use these projections for carrier evaluations made by `run` on this thread.
    pub fn scope<T>(self: &Arc<Self>, run: impl FnOnce() -> T) -> T {
        let previous = CURRENT.with(|current| current.replace(Some(Arc::clone(self))));
        let _scope = Scope(previous);
        run()
    }
}

struct SurfaceKey(Vec<u64>);

impl Drop for SurfaceKey {
    fn drop(&mut self) {
        self.0.clear();
        KEY_BUFFER.with(|buffer| {
            let mut buffer = buffer.borrow_mut();
            if self.0.capacity() > buffer.capacity() {
                *buffer = std::mem::take(&mut self.0);
            }
        });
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
    let shared = CURRENT.with(|current| current.borrow().clone());
    let Some(shared) = shared else {
        return run(budget);
    };
    if budget.exhausted() || budget.remaining() == 0 {
        return run(budget);
    }
    let Some(key) = surface_key(surface) else {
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
        if let Some(entry) = store
            .surfaces
            .get(key.0.as_slice())
            .and_then(|surface| {
                surface.entries.get(&query).or_else(|| {
                    surface
                        .entries
                        .get(&completed)
                        .filter(|entry| entry.work <= budget.remaining())
                })
            })
            .cloned()
        {
            Lookup::Hit(entry)
        } else if let Some(flight) = store
            .surfaces
            .get(key.0.as_slice())
            .and_then(|surface| surface.running.get(&query))
            .cloned()
        {
            if flight.runner == std::thread::current().id() {
                Lookup::Direct
            } else {
                Lookup::Wait(flight)
            }
        } else if store.full {
            Lookup::Direct
        } else {
            let available = if store.surfaces.contains_key(key.0.as_slice()) {
                true
            } else {
                let bytes = u64_from_index(key.0.len())
                    .checked_mul(8)
                    .and_then(|bytes| bytes.checked_add(256));
                if let Some(bytes) = bytes
                    .filter(|bytes| {
                        store
                            .bytes
                            .checked_add(*bytes)
                            .is_some_and(|total| total <= MAX_SHARED_PROJECTION_BYTES)
                    })
                    .filter(|_| store.surfaces.try_reserve(1).is_ok())
                {
                    store
                        .surfaces
                        .insert(Arc::from(key.0.as_slice()), Surface::default());
                    store.bytes += bytes;
                    true
                } else {
                    false
                }
            };
            if !available {
                Lookup::Direct
            } else if let Some(surface_key) = store
                .surfaces
                .get_key_value(key.0.as_slice())
                .map(|(key, _)| Arc::clone(key))
            {
                if let Some(surface) = store.surfaces.get_mut(key.0.as_slice()) {
                    if surface.running.try_reserve(1).is_ok() {
                        let flight = Arc::new(Flight {
                            runner: std::thread::current().id(),
                            result: Mutex::new(FlightResult::Running),
                            done: Condvar::new(),
                        });
                        surface.running.insert(query, Arc::clone(&flight));
                        Lookup::Run(flight, surface_key)
                    } else {
                        Lookup::Direct
                    }
                } else {
                    Lookup::Direct
                }
            } else {
                Lookup::Direct
            }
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
                if replay(ctx, budget, entry) {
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
        query,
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
    if store
        .bytes
        .checked_add(entry_bytes)
        .is_none_or(|total| total > MAX_SHARED_PROJECTION_BYTES)
    {
        if entry_bytes <= MAX_SHARED_PROJECTION_BYTES {
            store.full = true;
        }
        drop(store);
        return Ok(value);
    }
    let Some(surface) = store.surfaces.get_mut(key.0.as_slice()) else {
        drop(store);
        return Ok(value);
    };
    let query = if exhausted { query } else { completed };
    if !surface.entries.contains_key(&query) && surface.entries.try_reserve(1).is_ok() {
        surface.entries.insert(query, entry);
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

fn surface_key(surface: &NurbsSurface) -> Option<SurfaceKey> {
    let mut words = SurfaceKey(KEY_BUFFER.with(|buffer| std::mem::take(&mut *buffer.borrow_mut())));
    let mut add = |values: &[u64]| {
        if words.0.len().checked_add(values.len())? > MAX_SURFACE_KEY_WORDS {
            return None;
        }
        words.0.extend_from_slice(values);
        Some(())
    };
    add(&[
        u64::from(surface.u_degree()),
        u64::from(surface.v_degree()),
        u64::from(surface.u_periodic()),
        u64::from(surface.v_periodic()),
        u64::from(surface.normal_reversed()),
    ])?;
    let fit = surface.cache_fit_tolerance().map(FitTolerance::get);
    add(&[u64::from(fit.is_some()), fit.unwrap_or(0.0).to_bits()])?;
    for knots in [surface.u_knots(), surface.v_knots()] {
        add(&[u64_from_index(knots.len())])?;
        for value in knots.as_slice() {
            add(&[value.to_bits()])?;
        }
    }
    match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            add(&[0, u64_from_index(rows.len())])?;
            for row in rows {
                add(&[u64_from_index(row.len())])?;
                for pole in row {
                    let p = pole.get();
                    add(&[p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])?;
                }
            }
        }
        NurbsPoleGrid::Rational { rows } => {
            add(&[1, u64_from_index(rows.len())])?;
            for row in rows {
                add(&[u64_from_index(row.len())])?;
                for pole in row {
                    let p = pole.point.get();
                    add(&[
                        p.x.to_bits(),
                        p.y.to_bits(),
                        p.z.to_bits(),
                        pole.weight.get().to_bits(),
                    ])?;
                }
            }
        }
    }
    Some(words)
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
        crate::test_support::with_decode_context_over(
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
}
