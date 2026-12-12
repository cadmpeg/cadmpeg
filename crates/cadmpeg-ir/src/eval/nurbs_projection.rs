// SPDX-License-Identifier: Apache-2.0
//! Exact NURBS projection inputs and the rolling-ball contacts of a replay.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use cadmpeg_core::decode::u64_from_index;

use super::admission::EvaluationAdmission;
use super::EvaluationFailure;
use crate::geometry::legacy_cache::FitTolerance;
use crate::geometry::nurbs::{NurbsPoleGrid, NurbsSurface};
use crate::math::Point3;

// resource-cap: MAX_SURFACE_KEY_WORDS = N
const MAX_SURFACE_KEY_WORDS: usize = 32 * 1024;
// resource-cap: MAX_FOOT_BYTES = N
const MAX_FOOT_BYTES: usize = 2 * 1024 * 1024;

thread_local! {
    static KEY_BUFFER: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    static FEET: RefCell<Option<Arc<SupportFeet>>> = const { RefCell::new(None) };
}

/// The complete projection input of a surface, including signed zeros.
pub struct SurfaceKey(Vec<u64>);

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

impl SurfaceKey {
    /// The surface key, or no key if it would exceed the scratch limit.
    pub fn new(surface: &NurbsSurface) -> Option<Self> {
        let mut words = Self(KEY_BUFFER.with(|buffer| std::mem::take(&mut *buffer.borrow_mut())));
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

    /// The key in storage order.
    pub fn words(&self) -> &[u64] {
        &self.0
    }
}

type Foot = Option<(Point3, [f64; 2])>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Query {
    point: [u64; 3],
    start: Option<[u64; 2]>,
}

type Contacts = HashMap<Query, (Foot, usize)>;

#[derive(Default)]
struct Store {
    surfaces: HashMap<Box<[u64]>, Contacts>,
    bytes: usize,
}

impl Store {
    fn insert(&mut self, key: &[u64], query: Query, value: Foot, work: usize) {
        const ENTRY_BYTES: usize = 256;
        let Some(surface_bytes) = std::mem::size_of_val(key).checked_add(256) else {
            return;
        };
        let Some(required) = surface_bytes
            .checked_add(ENTRY_BYTES)
            .filter(|&n| n <= MAX_FOOT_BYTES)
        else {
            return;
        };
        if self.bytes > MAX_FOOT_BYTES - required {
            self.surfaces.clear();
            self.bytes = 0;
        }
        if !self.surfaces.contains_key(key) {
            if self.surfaces.try_reserve(1).is_err() {
                return;
            }
            self.surfaces.insert(key.into(), HashMap::new());
            self.bytes += surface_bytes;
        }
        if let Some(entries) = self.surfaces.get_mut(key) {
            if entries.try_reserve(1).is_ok() && entries.insert(query, (value, work)).is_none() {
                self.bytes += ENTRY_BYTES;
            }
        }
    }
}

/// NURBS contacts shared across the states of one rolling-ball construction.
#[derive(Default)]
pub struct SupportFeet {
    store: Mutex<Store>,
}

struct Scope(Option<Arc<SupportFeet>>);

impl Drop for Scope {
    fn drop(&mut self) {
        FEET.with(|current| *current.borrow_mut() = self.0.take());
    }
}

impl SupportFeet {
    /// Share the support projections made by this thread during `run`.
    pub fn scope<T>(self: &Arc<Self>, run: impl FnOnce() -> T) -> T {
        let _scope = Scope(FEET.with(|current| current.replace(Some(Arc::clone(self)))));
        run()
    }
}

/// A direct NURBS jet spends only evaluation steps. A smaller slice must
/// run the solve to reach the same refused step and leave the same balance.
pub(super) fn foot(
    admission: EvaluationAdmission<'_, '_>,
    surface: &NurbsSurface,
    point: Point3,
    start: Option<[f64; 2]>,
    solve: impl FnOnce() -> Result<Foot, EvaluationFailure<Point3>>,
) -> Result<Foot, EvaluationFailure<Point3>> {
    let Some(shared) = FEET.with(|current| current.borrow().clone()) else {
        return solve();
    };
    let Some(before) = admission.counted_work() else {
        return solve();
    };
    if super::charges_each_step() || admission.refusal().is_some() {
        return solve();
    }
    let Some(key) = SurfaceKey::new(surface) else {
        return solve();
    };
    let query = Query {
        point: [point.x.to_bits(), point.y.to_bits(), point.z.to_bits()],
        start: start.map(|uv| uv.map(f64::to_bits)),
    };
    let store = || shared.store.lock().unwrap_or_else(PoisonError::into_inner);
    let known = store()
        .surfaces
        .get(key.words())
        .and_then(|entries| entries.get(&query))
        .copied();
    if let Some((value, work)) = known {
        if work <= admission.work_allowance() {
            admission.work(work)?;
            return Ok(value);
        }
    }
    let value = solve()?;
    if let Some(work) = admission
        .counted_work()
        .and_then(|after| after.checked_sub(before))
    {
        if admission.refusal().is_none() {
            store().insert(key.words(), query, value, work);
        }
    }
    Ok(value)
}
