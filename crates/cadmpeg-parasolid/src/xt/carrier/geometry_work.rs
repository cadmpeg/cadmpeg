// SPDX-License-Identifier: Apache-2.0
//! Shared work accounting for adaptive geometry certification.

use cadmpeg_core::decode::{BudgetExhausted, DecodeContext, WorkBudget};
use std::cell::RefCell;
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

pub mod projections;

/// Floor of the adaptive geometry work admitted for one decoded model.
// resource-cap: MAX_ADAPTIVE_GEOMETRY_WORK = 4
pub const MAX_ADAPTIVE_GEOMETRY_WORK: usize = 8_000_000;

/// Floor of the geometry evaluation work admitted while completing
/// intersection pcurves for one decoded model.
///
/// Pcurve completion is a separate model-wide phase. Keeping its budget
/// independent prevents a large but valid completion set from exhausting the
/// carrier and topology-certification budget, while retaining a hard bound on
/// the completion phase itself.
// resource-cap: MAX_PCURVE_COMPLETION_GEOMETRY_WORK = 4
pub(crate) const MAX_PCURVE_COMPLETION_GEOMETRY_WORK: usize = 8_000_000;

/// Floor of the geometry evaluation work admitted while attaching completed
/// intersection pcurves to their coedges for one decoded model.
///
/// The attachment evaluates the ends of each completed lane on its support.
/// Its own budget keeps a lane that the completion phases completed from
/// staying unattached because those phases spent their work.
// resource-cap: MAX_PCURVE_ATTACHMENT_GEOMETRY_WORK = 4
pub(crate) const MAX_PCURVE_ATTACHMENT_GEOMETRY_WORK: usize = 8_000_000;

/// Geometry evaluation work admitted for the endpoint check of one FIN
/// pcurve against its edge vertices.
///
/// Each check takes a slice of its own, so its outcome does not depend on the
/// work that other checks or the certification and completion phases spent.
// resource-cap: MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK = 4
pub(crate) const MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK: usize = 1 << 20;

/// Floor of the geometry evaluation work admitted while validating serialized
/// EXT11 support-UV lanes for one decoded model.
// resource-cap: MAX_SERIALIZED_SUPPORT_UV_GEOMETRY_WORK = 4
pub(crate) const MAX_SERIALIZED_SUPPORT_UV_GEOMETRY_WORK: usize = 8_000_000;

/// Floor of the geometry evaluation work admitted while validating or
/// completing EXT11 support-UV lanes for one decoded model.
// resource-cap: MAX_SUPPORT_UV_COMPLETION_GEOMETRY_WORK = 4
pub(crate) const MAX_SUPPORT_UV_COMPLETION_GEOMETRY_WORK: usize = 8_000_000;

/// Floor of the geometry evaluation work admitted while continuing coupled
/// surface-intersection support lanes for one decoded model.
// resource-cap: MAX_COUPLED_SUPPORT_UV_GEOMETRY_WORK = 4
pub(crate) const MAX_COUPLED_SUPPORT_UV_GEOMETRY_WORK: usize = 8_000_000;

/// Geometry evaluation work admitted for the tangent at one inner point of a
/// chart that stores points alone. A chart has the work of its own points, so
/// a chart whose supports are costly does not take the work of the next.
pub(crate) const CHART_POINT_GEOMETRY_WORK: usize = 1 << 19;

/// Geometry evaluation work admitted for the tangents of all charts of one
/// decoded or written model that store points alone.
// resource-cap: MAX_POINT_CHART_GEOMETRY_WORK = 4
pub(crate) const MAX_POINT_CHART_GEOMETRY_WORK: usize = 1 << 29;

/// Geometry work each selected Parasolid record adds to a model-wide budget.
pub(super) const GEOMETRY_WORK_PER_RECORD: usize = 4096;

/// The limit of one model-wide geometry budget: [`GEOMETRY_WORK_PER_RECORD`]
/// per selected Parasolid record, and never below the phase's `floor`.
pub(crate) fn model_geometry_work_limit(floor: usize, records: usize) -> usize {
    records
        .checked_mul(GEOMETRY_WORK_PER_RECORD)
        .map_or(floor, |work| work.max(floor))
}

/// Geometry work each side of a charted intersection curve adds to a
/// model-wide intersection lane completion budget.
pub(super) const GEOMETRY_WORK_PER_INTERSECTION_LANE: usize = 65_536;

/// The limit of one model-wide intersection lane completion budget: the
/// record-scaled [`model_geometry_work_limit`], or
/// [`GEOMETRY_WORK_PER_INTERSECTION_LANE`] per lane side of the `charts`
/// charted intersection curves when that is larger.
///
/// The lane term sums over the lanes alone, so a model split into several
/// streams or decodes admits the same lane work as the whole model.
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
    /// The decode context every evaluation is admitted under.
    pub(crate) ctx: &'a DecodeContext<'a>,
    blend_frame_cache: Rc<RefCell<super::blend::BlendSurfaceFrameCache>>,
}

impl<'a> GeometryWorkBudget<'a> {
    /// Start one model-wide geometry budget from the caller context and limit.
    pub fn from_context(ctx: &'a DecodeContext<'_>, limit: usize) -> Self {
        Self {
            work: WorkBudget::new(limit),
            limit,
            ctx,
            blend_frame_cache: Rc::new(RefCell::new(
                super::blend::BlendSurfaceFrameCache::default(),
            )),
        }
    }

    /// A child slice of one lane attempt: `limit` work, or the whole limit of
    /// this budget when that is smaller. Returns `None` after exhausting this
    /// budget when it holds less than the slice.
    pub(super) fn lane_slice(&self, limit: usize) -> Option<GeometryWorkBudget<'_>> {
        let limit = limit.min(self.limit);
        if self.work.remaining() < limit {
            self.work.exhaust();
            return None;
        }
        Some(self.child_slice(limit))
    }

    /// A phase budget of `limit` work under the context and the blend-frame
    /// cache of this budget. Its work does not reach this budget.
    pub(crate) fn phase(&self, limit: usize) -> GeometryWorkBudget<'a> {
        self.over(WorkBudget::new(limit), Rc::clone(&self.blend_frame_cache))
    }

    /// A budget of `work` under the context of this budget.
    fn over(
        &self,
        work: WorkBudget,
        blend_frame_cache: Rc<RefCell<super::blend::BlendSurfaceFrameCache>>,
    ) -> GeometryWorkBudget<'a> {
        GeometryWorkBudget {
            limit: work.remaining(),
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

    /// A slice of at most `limit` work whose every charge also reaches this
    /// budget, under the context and the blend-frame cache of this budget.
    /// Exhausting the slice leaves this budget usable.
    pub(super) fn charging_slice(&self, limit: usize) -> GeometryWorkBudget<'_> {
        self.over(
            self.work.charging_slice(limit),
            Rc::clone(&self.blend_frame_cache),
        )
    }

    /// A slice of at most `limit` work under the context of this budget, with
    /// a blend-frame cache of its own. The work of the slice reaches this
    /// budget through [`WorkBudget::consume_child`].
    pub(crate) fn isolated_slice(&self, limit: usize) -> GeometryWorkBudget<'_> {
        self.over(
            self.work.child_slice(limit),
            Rc::new(RefCell::new(super::blend::BlendSurfaceFrameCache::default())),
        )
    }

    /// Record the rail orders that `slice` read, from sections or by
    /// assumption. Returns whether it read any.
    pub(crate) fn absorb_section_orders_assumed(&self, slice: &GeometryWorkBudget<'_>) -> bool {
        let assumed = slice.take_blend_section_orders_assumed();
        let read = slice.take_blend_section_orders_read();
        let any = !(assumed.is_empty() && read.is_empty());
        let mut cache = self.blend_frame_cache.borrow_mut();
        cache.extend_section_orders_assumed(assumed);
        cache.extend_section_orders_read(read);
        any
    }

    /// Drop the blend surface-frame certificates cached in this slice.
    pub(crate) fn clear_blend_frame_cache(&self) {
        self.blend_frame_cache.borrow_mut().clear();
    }

    /// Take the identities of the blends whose rail order this budget read
    /// by assumption.
    pub(crate) fn take_blend_section_orders_assumed(&self) -> std::collections::BTreeSet<String> {
        self.blend_frame_cache
            .borrow_mut()
            .take_section_orders_assumed()
    }

    /// Take the rail orders each blend read from its sections under this
    /// budget, as serialized ordinals of the `s = 0` support.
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

    /// The work of a lane slice of at most `limit`: `limit`, or the whole
    /// limit of this budget when that is smaller.
    pub(super) fn slice_limit(&self, limit: usize) -> usize {
        limit.min(self.limit)
    }

    /// The blend-frame certificates of this budget, frozen for the budgets of
    /// [`Self::forked`]; `None` for a forked budget.
    pub(super) fn frozen_blend_frame_cache(
        &self,
    ) -> Option<Arc<super::blend::BlendSurfaceFrameCache>> {
        self.blend_frame_cache.borrow().frozen()
    }

    /// A budget of `limit` work under `ctx` whose blend-frame cache reads
    /// `frozen` and records what it reads and writes. Its owner takes the
    /// record with [`Self::into_blend_frame_fork`] and makes it with
    /// [`Self::absorb_blend_frame_fork`] where [`Self::admits_blend_frame_fork`].
    pub(super) fn forked(
        ctx: &'a DecodeContext<'_>,
        limit: usize,
        frozen: &Arc<super::blend::BlendSurfaceFrameCache>,
    ) -> Self {
        Self {
            work: WorkBudget::new(limit),
            limit,
            ctx,
            blend_frame_cache: Rc::new(RefCell::new(super::blend::BlendSurfaceFrameCache::fork(
                frozen,
            ))),
        }
    }

    /// The record of the blend-frame cache of a [`Self::forked`] budget.
    /// `None` while a slice of this budget shares the cache.
    pub(super) fn into_blend_frame_fork(self) -> Option<super::blend::BlendSurfaceFrameCache> {
        Rc::try_unwrap(self.blend_frame_cache)
            .ok()
            .map(RefCell::into_inner)
    }

    /// Whether the reads of `fork` find the same certificates in the
    /// blend-frame cache of this budget.
    pub(super) fn admits_blend_frame_fork(
        &self,
        fork: &super::blend::BlendSurfaceFrameCache,
    ) -> bool {
        self.blend_frame_cache.borrow().admits(fork)
    }

    /// Make the writes of an admitted fork in the blend-frame cache of this
    /// budget.
    pub(super) fn absorb_blend_frame_fork(&self, fork: super::blend::BlendSurfaceFrameCache) {
        self.blend_frame_cache.borrow_mut().absorb(fork);
    }

    /// Charge `work` that a slice of this budget consumed elsewhere, as
    /// [`WorkBudget::consume_child`] charges a child's work.
    ///
    /// # Errors
    ///
    /// [`BudgetExhausted`] when `work` is above the remainder of this budget,
    /// which then marks itself exhausted.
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
        GEOMETRY_WORK_PER_INTERSECTION_LANE, GEOMETRY_WORK_PER_RECORD, MAX_ADAPTIVE_GEOMETRY_WORK,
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

    #[test]
    fn model_geometry_work_scales_with_records_above_the_floor() {
        let floor = MAX_ADAPTIVE_GEOMETRY_WORK;
        let past_floor = floor / GEOMETRY_WORK_PER_RECORD * 4;
        assert_eq!(model_geometry_work_limit(floor, 0), floor);
        assert_eq!(model_geometry_work_limit(floor, 100), floor);
        assert_eq!(
            model_geometry_work_limit(floor, past_floor),
            past_floor * GEOMETRY_WORK_PER_RECORD
        );
        assert_eq!(model_geometry_work_limit(floor, usize::MAX), floor);
    }
}
