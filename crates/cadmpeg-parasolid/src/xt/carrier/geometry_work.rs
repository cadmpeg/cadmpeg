// SPDX-License-Identifier: Apache-2.0
//! Shared work accounting for adaptive geometry certification.

use cadmpeg_core::decode::{AtomicWorkPool, BudgetExhausted, DecodeContext, WorkBudget};
use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

pub mod projections;

/// Floor of the adaptive geometry work admitted for one decoded model.
// resource-cap: MAX_ADAPTIVE_GEOMETRY_WORK = 4
pub const MAX_ADAPTIVE_GEOMETRY_WORK: usize = 8_000_000;

// resource-cap: MAX_PCURVE_COMPLETION_GEOMETRY_WORK = 4
pub(crate) const MAX_PCURVE_COMPLETION_GEOMETRY_WORK: usize = 8_000_000;

// resource-cap: MAX_PCURVE_ATTACHMENT_GEOMETRY_WORK = 4
pub(crate) const MAX_PCURVE_ATTACHMENT_GEOMETRY_WORK: usize = 8_000_000;

/// The geometry work that one check of a fin parameter curve against its edge
/// can use.
// resource-cap: MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK = 4
pub const MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK: usize = 1 << 20;

// resource-cap: MAX_SERIALIZED_SUPPORT_UV_GEOMETRY_WORK = 4
pub(crate) const MAX_SERIALIZED_SUPPORT_UV_GEOMETRY_WORK: usize = 8_000_000;

// resource-cap: MAX_SUPPORT_UV_COMPLETION_GEOMETRY_WORK = 4
pub(crate) const MAX_SUPPORT_UV_COMPLETION_GEOMETRY_WORK: usize = 8_000_000;

// resource-cap: MAX_COUPLED_SUPPORT_UV_GEOMETRY_WORK = 4
pub(crate) const MAX_COUPLED_SUPPORT_UV_GEOMETRY_WORK: usize = 8_000_000;

/// Geometry evaluation work admitted for the tangent at one inner point of a
/// chart that stores points alone. A chart has the work of its own points, so
/// a chart whose supports are costly does not take the work of the next.
pub(crate) const CHART_POINT_GEOMETRY_WORK: usize = 1 << 19;

/// Geometry evaluation work admitted once for each such chart, for the first
/// feet on its supports. They are searched without a near start, on each blend
/// of a chain, however few points the chart has.
pub(crate) const CHART_START_GEOMETRY_WORK: usize = 1 << 20;

/// Geometry evaluation work admitted for the tangents of all charts of one
/// decoded or written model that store points alone.
// resource-cap: MAX_POINT_CHART_GEOMETRY_WORK = 4
pub(crate) const MAX_POINT_CHART_GEOMETRY_WORK: usize = 1 << 29;

pub(super) const GEOMETRY_WORK_PER_RECORD: usize = 4096;

pub(crate) fn model_geometry_work_limit(floor: usize, records: usize) -> usize {
    records
        .checked_mul(GEOMETRY_WORK_PER_RECORD)
        .map_or(floor, |work| work.max(floor))
}

pub(super) const GEOMETRY_WORK_PER_INTERSECTION_LANE: usize = 65_536;

pub(crate) fn lane_geometry_work_limit(floor: usize, records: usize, charts: usize) -> usize {
    let record_limit = model_geometry_work_limit(floor, records);
    charts
        .checked_mul(2 * GEOMETRY_WORK_PER_INTERSECTION_LANE)
        .map_or(record_limit, |work| work.max(record_limit))
}

/// Local geometry work slice plus the cache of the blend-geometry certificates
/// and surface fits that the same slice paid for.
pub struct GeometryWorkBudget<'a> {
    work: WorkBudget,
    limit: usize,
    workers: Cell<usize>,
    pub(crate) ctx: &'a DecodeContext<'a>,
    blend_frame_cache: Rc<RefCell<super::blend::BlendSurfaceFrameCache>>,
}

impl<'a> GeometryWorkBudget<'a> {
    fn build(
        ctx: &'a DecodeContext<'_>,
        work: WorkBudget,
        limit: usize,
        blend_frame_cache: super::blend::BlendSurfaceFrameCache,
    ) -> Self {
        Self {
            work,
            limit,
            workers: Cell::new(cadmpeg_core::parallelism()),
            ctx,
            blend_frame_cache: Rc::new(RefCell::new(blend_frame_cache)),
        }
    }

    /// Start one model-wide geometry budget from the caller context and limit.
    pub fn from_context(ctx: &'a DecodeContext<'_>, limit: usize) -> Self {
        Self::build(
            ctx,
            WorkBudget::new(limit),
            limit,
            super::blend::BlendSurfaceFrameCache::default(),
        )
    }

    pub(crate) fn from_context_drawing_from(
        ctx: &'a DecodeContext<'_>,
        pool: &Arc<AtomicWorkPool>,
        limit: usize,
    ) -> Self {
        Self::build(
            ctx,
            WorkBudget::drawing_from(pool, limit),
            limit,
            super::blend::BlendSurfaceFrameCache::default(),
        )
    }

    pub(crate) fn workers(&self) -> usize {
        self.workers.get()
    }

    pub(crate) fn with_workers<R>(&self, workers: usize, run: impl FnOnce() -> R) -> R {
        struct Restore<'b, 'a>(&'b GeometryWorkBudget<'a>, usize);
        impl Drop for Restore<'_, '_> {
            fn drop(&mut self) {
                self.0.workers.set(self.1);
            }
        }
        let previous = self.workers.replace(workers);
        let _restore = Restore(self, previous);
        run()
    }

    pub(super) fn lane_slice(&self, limit: usize) -> Option<GeometryWorkBudget<'_>> {
        let limit = limit.min(self.limit);
        if self.work.remaining() < limit {
            self.work.exhaust();
            return None;
        }
        Some(self.child_slice(limit))
    }

    /// A budget of `limit` work units of its own. It shares the blend cache.
    #[must_use]
    pub fn phase(&self, limit: usize) -> GeometryWorkBudget<'a> {
        self.over(WorkBudget::new(limit), Rc::clone(&self.blend_frame_cache))
    }

    fn over(
        &self,
        work: WorkBudget,
        blend_frame_cache: Rc<RefCell<super::blend::BlendSurfaceFrameCache>>,
    ) -> GeometryWorkBudget<'a> {
        GeometryWorkBudget {
            limit: work.remaining(),
            workers: Cell::new(self.workers.get()),
            work,
            ctx: self.ctx,
            blend_frame_cache,
        }
    }

    pub(super) fn child_slice(&self, limit: usize) -> GeometryWorkBudget<'_> {
        self.over(
            self.work.child_slice(limit),
            Rc::clone(&self.blend_frame_cache),
        )
    }

    pub(super) fn charging_slice(&self, limit: usize) -> GeometryWorkBudget<'_> {
        self.over(
            self.work.charging_slice(limit),
            Rc::clone(&self.blend_frame_cache),
        )
    }

    pub(crate) fn isolated_slice(&self, limit: usize) -> GeometryWorkBudget<'_> {
        self.over(
            self.work.child_slice(limit),
            Rc::new(RefCell::new(super::blend::BlendSurfaceFrameCache::default())),
        )
    }

    pub(crate) fn absorb_section_orders_assumed(&self, slice: &GeometryWorkBudget<'_>) -> bool {
        let assumed = slice.take_blend_section_orders_assumed();
        let read = slice.take_blend_section_orders_read();
        let any = !(assumed.is_empty() && read.is_empty());
        let mut cache = self.blend_frame_cache.borrow_mut();
        cache.extend_section_orders_assumed(assumed);
        cache.extend_section_orders_read(read);
        any
    }

    pub(crate) fn clear_blend_frame_cache(&self) {
        self.blend_frame_cache.borrow_mut().clear();
    }

    pub(crate) fn take_blend_section_orders_assumed(&self) -> std::collections::BTreeSet<String> {
        self.blend_frame_cache
            .borrow_mut()
            .take_section_orders_assumed()
    }

    pub(crate) fn take_blend_section_orders_read(
        &self,
    ) -> std::collections::BTreeMap<String, std::collections::BTreeSet<usize>> {
        self.blend_frame_cache
            .borrow_mut()
            .take_section_orders_read()
    }

    pub(super) fn blend_frame_cache(&self) -> &RefCell<super::blend::BlendSurfaceFrameCache> {
        self.blend_frame_cache.as_ref()
    }

    pub(super) fn slice_limit(&self, limit: usize) -> usize {
        limit.min(self.limit)
    }

    pub(super) fn frozen_blend_frame_cache(
        &self,
    ) -> Option<Arc<super::blend::BlendSurfaceFrameCache>> {
        self.blend_frame_cache.borrow().frozen()
    }

    pub(super) fn forked(
        ctx: &'a DecodeContext<'_>,
        limit: usize,
        frozen: &Arc<super::blend::BlendSurfaceFrameCache>,
    ) -> Self {
        Self::build(
            ctx,
            WorkBudget::new(limit),
            limit,
            super::blend::BlendSurfaceFrameCache::fork(frozen),
        )
    }

    pub(super) fn into_blend_frame_fork(self) -> Option<super::blend::BlendSurfaceFrameCache> {
        Rc::try_unwrap(self.blend_frame_cache)
            .ok()
            .map(RefCell::into_inner)
    }

    pub(super) fn admits_blend_frame_fork(
        &self,
        fork: &super::blend::BlendSurfaceFrameCache,
    ) -> bool {
        self.blend_frame_cache.borrow().admits(fork)
    }

    pub(super) fn absorb_blend_frame_fork(&self, fork: super::blend::BlendSurfaceFrameCache) {
        self.blend_frame_cache.borrow_mut().absorb(fork);
    }

    /// Takes what a fork computed, if at least `required` work remains and
    /// `commit` joins the fork to its context, and charges `work`.
    pub(crate) fn commit_charged<T>(
        &self,
        required: usize,
        work: usize,
        commit: impl FnOnce() -> Option<T>,
    ) -> Option<T> {
        if self.exhausted() || self.remaining() < required.max(work) {
            return None;
        }
        let value = commit()?;
        let charged = self.charge_by(work);
        debug_assert!(charged);
        Some(value)
    }

    /// Commits, in order, the longest prefix of `forks` for which `admit`
    /// gives a cost, `(required, work)` of [`Self::commit_charged`], and which
    /// this budget can pay. Hands each value with its trace to `take`, and
    /// returns the length of the prefix. The caller runs the other items.
    pub(crate) fn commit_prefix<T>(
        &self,
        forks: Vec<cadmpeg_core::decode::Forked<T>>,
        mut admit: impl FnMut(&T) -> Option<(usize, usize)>,
        mut take: impl FnMut(T, cadmpeg_core::decode::DecodeTrace),
    ) -> usize {
        forks
            .into_iter()
            .map_while(|fork| {
                let (required, work) = admit(&fork.value)?;
                let (value, trace) =
                    self.commit_charged(required, work, || self.ctx.commit_fork_with_trace(fork))?;
                take(value, trace);
                Some(())
            })
            .count()
    }

    /// [`Self::commit_charged`] for a fork with a blend-frame cache, which
    /// this budget absorbs.
    fn admit_fork<T>(
        &self,
        fork: Option<
            cadmpeg_core::decode::Forked<(T, usize, super::blend::BlendSurfaceFrameCache)>,
        >,
        required: usize,
        work: usize,
        check: impl FnOnce(&T, usize) -> bool,
    ) -> Option<T> {
        let fork = fork?;
        let (value, _, frames) = self.commit_charged(required, work, || {
            let (value, side_work, frames) = &fork.value;
            (check(value, *side_work)
                && self.admits_blend_frame_fork(frames)
                && self.ctx.commit_fork(&fork))
            .then_some(fork.value)
        })?;
        self.absorb_blend_frame_fork(frames);
        Some(value)
    }

    pub(super) fn take_side_fork<T>(
        &self,
        fork: Option<
            cadmpeg_core::decode::Forked<(T, usize, super::blend::BlendSurfaceFrameCache)>,
        >,
        min_remaining: usize,
        side_budget: &WorkBudget,
        check: impl FnOnce(&T) -> bool,
    ) -> Option<T> {
        let mut side = 0;
        let value = self.admit_fork(fork, min_remaining, 0, |value, side_work| {
            side = side_work;
            side_budget.remaining() >= side_work && check(value)
        })?;
        if side > 0 {
            let charged = side_budget.charge_by(side);
            debug_assert!(charged);
        }
        Some(value)
    }

    pub(super) fn accept_fork<T>(
        &self,
        fork: Option<
            cadmpeg_core::decode::Forked<(T, usize, super::blend::BlendSurfaceFrameCache)>,
        >,
        min_remaining: usize,
        check: impl FnOnce(&T) -> bool,
    ) -> Option<T> {
        let work = fork.as_ref().map_or(0, |fork| fork.value.1);
        self.admit_fork(fork, min_remaining, work, |value, _| check(value))
    }

    pub(super) fn consume_work(&self, work: usize) -> Result<(), BudgetExhausted> {
        let spent = WorkBudget::new(work);
        spent.exhaust();
        self.work.consume_child(&spent)
    }
}

impl Deref for GeometryWorkBudget<'_> {
    type Target = WorkBudget;

    fn deref(&self) -> &Self::Target {
        &self.work
    }
}

#[cfg(test)]
mod tests {
    use super::{
        lane_geometry_work_limit, model_geometry_work_limit, GeometryWorkBudget,
        GEOMETRY_WORK_PER_INTERSECTION_LANE, MAX_ADAPTIVE_GEOMETRY_WORK,
    };

    #[test]
    fn lane_geometry_work_adds_over_the_lanes_of_a_split_model() {
        let floor = MAX_ADAPTIVE_GEOMETRY_WORK;
        assert_eq!(lane_geometry_work_limit(floor, 0, 0), floor);
        assert_eq!(
            lane_geometry_work_limit(floor, 100, 0),
            model_geometry_work_limit(floor, 100)
        );
        let charts = 4 * floor / GEOMETRY_WORK_PER_INTERSECTION_LANE;
        let whole = lane_geometry_work_limit(floor, 0, charts);
        assert_eq!(whole, charts * 2 * GEOMETRY_WORK_PER_INTERSECTION_LANE);
        assert_eq!(
            lane_geometry_work_limit(floor, 0, charts / 2)
                + lane_geometry_work_limit(floor, 0, charts - charts / 2),
            whole
        );
        assert_eq!(
            lane_geometry_work_limit(floor, 0, usize::MAX),
            model_geometry_work_limit(floor, 0)
        );
    }

    #[test]
    fn lane_slice_takes_the_whole_slice_or_exhausts_the_phase() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let parent = GeometryWorkBudget::from_context(&ctx, 10);
        let lane = parent.lane_slice(4).expect("the phase holds a whole slice");
        assert!(lane.charge_by(4));
        assert!(!lane.charge());
        assert!(parent.consume_child(&lane).is_ok());
        assert_eq!(parent.remaining(), 6);
        assert!(!parent.exhausted());
        assert!(parent.lane_slice(7).is_none());
        assert!(parent.exhausted());
        let small = GeometryWorkBudget::from_context(&ctx, 3);
        let whole = small
            .lane_slice(4)
            .expect("a phase below one slice admits its whole limit");
        assert!(whole.charge_by(3));
        assert!(!whole.charge());
    }

    #[test]
    fn a_charging_slice_charges_its_budget_and_stops_alone() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let lane = GeometryWorkBudget::from_context(&ctx, 10);
        let pass = lane.charging_slice(lane.remaining() / 2);
        assert!(pass.charge_by(5));
        assert!(!pass.charge());
        assert!(pass.exhausted());
        assert_eq!(lane.remaining(), 5);
        assert!(!lane.exhausted());
        let last = lane.charging_slice(lane.remaining());
        assert!(last.charge_by(5));
        assert_eq!(lane.remaining(), 0);
        assert!(!lane.charge());
    }

    #[test]
    fn an_isolated_slice_keeps_its_frame_cache_and_hands_on_its_assumptions() {
        use std::collections::BTreeSet;
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let phase = GeometryWorkBudget::from_context(&ctx, 10);
        let slice = phase.isolated_slice(4);
        assert!(!std::rc::Rc::ptr_eq(
            &phase.blend_frame_cache,
            &slice.blend_frame_cache
        ));
        assert!(slice.charge_by(4));
        assert!(!slice.charge());
        assert_eq!(phase.remaining(), 10);
        assert!(phase.consume_child(&slice).is_ok());
        assert_eq!(phase.remaining(), 6);
        let assumed = BTreeSet::from(["test:model:blend-surf#1".to_owned()]);
        slice
            .blend_frame_cache()
            .borrow_mut()
            .extend_section_orders_assumed(assumed.clone());
        phase.absorb_section_orders_assumed(&slice);
        assert_eq!(phase.take_blend_section_orders_assumed(), assumed);
        assert!(slice.take_blend_section_orders_assumed().is_empty());
    }
}
