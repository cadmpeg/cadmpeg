// SPDX-License-Identifier: Apache-2.0
//! The work allowance of one measurement pass and the slices each item draws
//! from it.
//!
//! One `measure` call owns one pass allowance that scales with the document:
//! `max(MEASURE_PASS_WORK_FLOOR, k × (faces + edges))`. Each face and each
//! edge draws a capped slice that charges the pass as it works. An item whose
//! slice runs out reports its remaining quantities as
//! `evaluation.work-exhausted`; the measurement continues.
//!
//! The check findings pass draws the same allowance and slices. An item
//! whose slice runs out is not checked.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::{EvaluationFailure, PcurvePointTangent};
use cadmpeg_ir::units::FinitePoint2;

use crate::canonical::placement::Placement;
use crate::canonical::surface::canal::{CanalColumn, CanalFrame, FootGrid};
use crate::failure::{Measure, MeasureFailure};
use crate::reason::UnavailableReason;
use crate::FastMap;

/// The smallest pass allowance: one full face slice.
pub const MEASURE_PASS_WORK_FLOOR: usize = 1 << 26;

/// Pass allowance per face and edge of the document under the desktop
/// profile.
// resource-cap: MAX_MEASURE_PASS_WORK_PER_ITEM = 4
pub const MAX_MEASURE_PASS_WORK_PER_ITEM: usize = 1 << 22;

/// Pass allowance per face and edge of the document under the service
/// profile.
// resource-cap: MAX_MEASURE_PASS_WORK_PER_ITEM_SERVICE = 4
pub const MAX_MEASURE_PASS_WORK_PER_ITEM_SERVICE: usize = 1 << 18;

const COMPARE_PAIR_WORK_FLOOR: usize = 1 << 20;

// resource-cap: MAX_COMPARE_PAIR_WORK_PER_BODY = N
const MAX_COMPARE_PAIR_WORK_PER_BODY: usize = 1 << 12;

// resource-cap: MAX_COMPARE_PAIR_WORK_PER_BODY_SERVICE = N
const MAX_COMPARE_PAIR_WORK_PER_BODY_SERVICE: usize = 1 << 8;

/// One face slice: traversal, resolver, regions, quadrature, extents, box and
/// flux of one face.
// resource-cap: MAX_FACE_MEASURE_WORK = 4
const MAX_FACE_MEASURE_WORK: usize = 1 << 26;

// resource-cap: MAX_EDGE_MEASURE_WORK = 4
const MAX_EDGE_MEASURE_WORK: usize = 1 << 22;

// resource-cap: MAX_REUSED_EVALUATIONS = N
const MAX_REUSED_EVALUATIONS: usize = 1 << 16;

// resource-cap: MAX_REUSED_CANAL_COLUMNS = N
const MAX_REUSED_CANAL_COLUMNS: usize = 1 << 15;

// resource-cap: MAX_REUSED_CANALS = N
const MAX_REUSED_CANALS: usize = 64;

/// The work profile of a measurement pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WorkProfile {
    /// Generous allowance for interactive use.
    #[default]
    Desktop,
    /// Tight allowance for unattended use.
    Service,
}

impl WorkProfile {
    /// The pass allowance for a document of `items` faces and edges, absent
    /// when it does not fit a `usize`.
    #[must_use]
    pub fn pass_allowance(self, items: usize) -> Option<usize> {
        let per_item = match self {
            Self::Desktop => MAX_MEASURE_PASS_WORK_PER_ITEM,
            Self::Service => MAX_MEASURE_PASS_WORK_PER_ITEM_SERVICE,
        };
        items
            .checked_mul(per_item)
            .map(|scaled| scaled.max(MEASURE_PASS_WORK_FLOOR))
    }

    /// The pair allowance of an ID-free comparison of `bodies` bodies of
    /// both documents, absent when it does not fit a `usize`.
    #[must_use]
    pub fn pair_allowance(self, bodies: usize) -> Option<usize> {
        let per_body = match self {
            Self::Desktop => MAX_COMPARE_PAIR_WORK_PER_BODY,
            Self::Service => MAX_COMPARE_PAIR_WORK_PER_BODY_SERVICE,
        };
        bodies
            .checked_mul(per_body)
            .map(|scaled| scaled.max(COMPARE_PAIR_WORK_FLOOR))
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum ItemKind {
    Face,
    Edge,
}

pub(crate) struct PassAllowance {
    allowance: usize,
    work: WorkBudget,
    starved: Cell<bool>,
    face_limit: usize,
    edge_limit: usize,
    wanted: Option<Wanted>,
}

struct Wanted {
    position: usize,
    last: Arc<AtomicUsize>,
}

impl PassAllowance {
    pub(crate) fn new(allowance: usize) -> Self {
        Self {
            allowance,
            work: WorkBudget::new(allowance),
            starved: Cell::new(false),
            face_limit: MAX_FACE_MEASURE_WORK,
            edge_limit: MAX_EDGE_MEASURE_WORK,
            wanted: None,
        }
    }

    pub(crate) const fn allowance(&self) -> usize {
        self.allowance
    }

    pub(crate) fn used(&self) -> usize {
        self.work.consumed()
    }

    pub(crate) fn remaining(&self) -> usize {
        self.work.remaining()
    }

    pub(crate) const fn face_limit(&self) -> usize {
        self.face_limit
    }

    pub(crate) const fn edge_limit(&self) -> usize {
        self.edge_limit
    }

    pub(crate) fn with_limits(allowance: usize, face_limit: usize, edge_limit: usize) -> Self {
        Self {
            allowance,
            work: WorkBudget::new(allowance),
            starved: Cell::new(false),
            face_limit,
            edge_limit,
            wanted: None,
        }
    }

    pub(crate) fn wanted_up_to(mut self, position: usize, last: Arc<AtomicUsize>) -> Self {
        self.wanted = Some(Wanted { position, last });
        self
    }

    fn unwanted(&self) -> bool {
        self.wanted
            .as_ref()
            .is_some_and(|wanted| wanted.position > wanted.last.load(Ordering::Relaxed))
    }

    pub(crate) fn charge_committed(&self, units: usize) -> bool {
        self.work.charge_by(units)
    }

    pub(crate) fn exhausted(&self) -> bool {
        self.starved.get()
    }

    pub(crate) fn face_slice(&self) -> ItemBudget<'_> {
        self.slice(self.face_limit)
    }

    pub(crate) fn edge_slice(&self) -> ItemBudget<'_> {
        self.slice(self.edge_limit)
    }

    pub(crate) const fn limit(&self, kind: ItemKind) -> usize {
        match kind {
            ItemKind::Face => self.face_limit,
            ItemKind::Edge => self.edge_limit,
        }
    }

    pub(crate) fn item_slice(&self, kind: ItemKind) -> ItemBudget<'_> {
        self.slice(self.limit(kind))
    }

    fn slice(&self, limit: usize) -> ItemBudget<'_> {
        MEASURING.fetch_add(1, Ordering::Relaxed);
        ItemBudget {
            work: self.work.charging_slice(limit),
            truncated: self.work.remaining() < limit,
            pass: self,
            memo: RwLock::default(),
            clears: Cell::new(0),
            ahead: None,
            measuring: true,
        }
    }

    pub(crate) fn ahead_slice<'a>(&'a self, memo: &'a Memo, clears: usize) -> ItemBudget<'a> {
        let mut slice = self.face_slice();
        slice.ahead = Some(Ahead {
            memo,
            clears,
            missed: RefCell::default(),
            kept: RefCell::default(),
            diverged: Cell::new(false),
        });
        slice
    }
}

static MEASURING: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn idle_threads() -> usize {
    cadmpeg_core::parallelism()
        .checked_sub(MEASURING.load(Ordering::Relaxed))
        .map_or(0, |n| n)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Reusable {
    /// The parameter-plane point of a pcurve.
    PcurvePoint(usize, u64),
    /// The parameter-plane point and tangent of a pcurve, from one
    /// evaluation.
    PcurvePointTangent(usize, u64),
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Kept {
    Point(FinitePoint2),
    PointTangent(PcurvePointTangent),
}

pub(crate) trait Keep: Copy {
    fn kept(self) -> Kept;
    fn of(kept: Kept) -> Option<Self>;
}

impl Keep for FinitePoint2 {
    fn kept(self) -> Kept {
        Kept::Point(self)
    }

    fn of(kept: Kept) -> Option<Self> {
        match kept {
            Kept::Point(point) => Some(point),
            Kept::PointTangent(_) => None,
        }
    }
}

impl Keep for PcurvePointTangent {
    fn kept(self) -> Kept {
        Kept::PointTangent(self)
    }

    fn of(kept: Kept) -> Option<Self> {
        match kept {
            Kept::PointTangent(value) => Some(value),
            Kept::Point(_) => None,
        }
    }
}

pub(crate) struct ItemBudget<'pass> {
    work: WorkBudget,
    truncated: bool,
    pass: &'pass PassAllowance,
    /// Values computed under this slice.
    memo: RwLock<Memo>,
    /// Times the slice forgot the canal columns it kept.
    clears: Cell<usize>,
    /// The memos and records of a slice that measures ahead of an item.
    ahead: Option<Ahead<'pass>>,
    /// Whether the slice counts in [`MEASURING`].
    measuring: bool,
}

impl Drop for ItemBudget<'_> {
    fn drop(&mut self) {
        if self.measuring {
            MEASURING.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

#[derive(Default)]
pub(crate) struct Memo {
    /// Values of reusable calls.
    reused: FastMap<Reusable, Kept>,
    /// Canal columns and foot grids.
    columns: ReusedColumns,
}

#[derive(Clone, Copy, PartialEq)]
enum MemoKey {
    Reused(Reusable),
    Frame((usize, Placement), u64),
    Column((usize, Placement), u64),
    Grid((usize, Placement), usize),
}

enum Insert {
    Reused(Reusable, Kept),
    Frame((usize, Placement), f64, CanalFrame),
    Column((usize, Placement), f64, Box<CanalColumn>),
    Grid((usize, Placement), usize, FootGrid),
}

impl Insert {
    fn canal(&self) -> Option<(usize, Placement)> {
        match self {
            Self::Reused(..) => None,
            Self::Frame(canal, ..) | Self::Column(canal, ..) | Self::Grid(canal, ..) => {
                Some(*canal)
            }
        }
    }
}

struct Ahead<'a> {
    memo: &'a Memo,
    clears: usize,
    /// Keys looked up that neither the item's memos nor this slice held.
    missed: RefCell<Vec<MemoKey>>,
    /// Values this slice kept, in order.
    kept: RefCell<Vec<Insert>>,
    /// Whether this slice declined to keep a value that the item slice
    /// would keep.
    diverged: Cell<bool>,
}

impl Ahead<'_> {
    fn miss(&self, key: MemoKey) {
        self.missed.borrow_mut().push(key);
    }

    fn keep(&self, insert: Insert, kept: bool) {
        if !kept {
            self.diverged.set(true);
        }
        self.kept.borrow_mut().push(insert);
    }
}

pub(crate) struct Record {
    units: usize,
    clears: usize,
    missed: Vec<MemoKey>,
    kept: Vec<Insert>,
    diverged: bool,
}

#[derive(Clone, Copy)]
enum CanalEntry {
    Frame(CanalFrame),
    Column(CanalColumn),
}

#[derive(Default)]
struct ReusedColumns {
    canals: Vec<(usize, Placement)>,
    columns: FastMap<(usize, u64), CanalEntry>,
    grids: FastMap<(usize, usize), FootGrid>,
}

impl ReusedColumns {
    fn column(&self, canal: (usize, Placement), t: u64) -> Option<CanalColumn> {
        let canal = self.canals.iter().position(|known| *known == canal)?;
        match self.columns.get(&(canal, t)).copied()? {
            CanalEntry::Column(column) => Some(column),
            CanalEntry::Frame(_) => None,
        }
    }

    fn frame(&self, canal: (usize, Placement), t: u64) -> Option<CanalFrame> {
        let canal = self.canals.iter().position(|known| *known == canal)?;
        Some(match self.columns.get(&(canal, t)).copied()? {
            CanalEntry::Frame(frame) => frame,
            CanalEntry::Column(column) => column.centre(),
        })
    }

    fn grid(&self, canal: (usize, Placement), support: usize) -> Option<FootGrid> {
        let canal = self.canals.iter().position(|known| *known == canal)?;
        self.grids.get(&(canal, support)).cloned()
    }

    fn holds(&self, key: MemoKey) -> bool {
        match key {
            MemoKey::Reused(_) => false,
            MemoKey::Frame(canal, t) => self.frame(canal, t).is_some(),
            MemoKey::Column(canal, t) => self.column(canal, t).is_some(),
            MemoKey::Grid(canal, support) => self.grid(canal, support).is_some(),
        }
    }

    fn canal(&mut self, canal: (usize, Placement)) -> Option<usize> {
        let known = self.canals.iter().position(|known| *known == canal);
        known.or_else(|| {
            (self.canals.len() < MAX_REUSED_CANALS).then(|| {
                self.canals.push(canal);
                self.canals.len() - 1
            })
        })
    }
}

impl ItemBudget<'_> {
    pub(crate) fn local_slice(&self, limit: usize) -> ItemBudget<'_> {
        ItemBudget {
            work: self.work.charging_slice(limit),
            truncated: self.truncated && self.work.remaining() < limit,
            pass: self.pass,
            memo: RwLock::default(),
            clears: Cell::new(0),
            ahead: None,
            measuring: false,
        }
    }

    pub(crate) const fn memo(&self) -> &RwLock<Memo> {
        &self.memo
    }

    pub(crate) fn clears(&self) -> usize {
        self.clears.get()
    }

    fn read(&self) -> RwLockReadGuard<'_, Memo> {
        self.memo.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, Memo> {
        self.memo.write().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn record(&self) -> Option<Record> {
        let ahead = self.ahead.as_ref()?;
        (!self.work.exhausted()).then(|| Record {
            units: self.work.consumed(),
            clears: ahead.clears,
            missed: ahead.missed.take(),
            kept: ahead.kept.take(),
            diverged: ahead.diverged.get(),
        })
    }

    pub(crate) fn admits(&self, ctx: &DecodeContext<'_>, record: &Record) -> bool {
        if record.diverged
            || record.clears != self.clears.get()
            || ctx.resource_refusal().is_some()
            || self.pass.unwanted()
            || record.units > self.work.remaining()
            || self.work.exhausted()
        {
            return false;
        }
        let memo = self.read();
        let (reused, columns) = (&memo.reused, &memo.columns);
        let held = |key: MemoKey| match key {
            MemoKey::Reused(call) => reused.contains_key(&call),
            key => columns.holds(key),
        };
        if record.missed.iter().any(|key| held(*key)) {
            return false;
        }
        let count =
            |kind: fn(&Insert) -> bool| record.kept.iter().filter(|insert| kind(insert)).count();
        let mut canals: Vec<(usize, Placement)> = Vec::new();
        for canal in record.kept.iter().filter_map(Insert::canal) {
            if !columns.canals.contains(&canal) && !canals.contains(&canal) {
                canals.push(canal);
            }
        }
        reused.len() + count(|insert| matches!(insert, Insert::Reused(..)))
            <= MAX_REUSED_EVALUATIONS
            && columns.columns.len()
                + count(|insert| matches!(insert, Insert::Column(..) | Insert::Frame(..)))
                <= MAX_REUSED_CANAL_COLUMNS
            && columns.canals.len() + canals.len() <= MAX_REUSED_CANALS
    }

    pub(crate) fn commit(&self, record: Record) {
        // discarded-value: `admits` checked that the slice can pay the units.
        let _ = self.work.charge_by(record.units);
        for insert in record.kept {
            match insert {
                Insert::Reused(call, value) => {
                    self.write().reused.insert(call, value);
                }
                Insert::Frame(canal, t, frame) => self.keep_canal_frame(canal, t, frame),
                Insert::Column(canal, t, column) => self.keep_canal_column(canal, t, *column),
                Insert::Grid(canal, support, grid) => self.keep_foot_grid(canal, support, grid),
            }
        }
    }

    pub(crate) const fn slice(&self) -> &WorkBudget {
        &self.work
    }

    pub(crate) fn remaining(&self) -> usize {
        self.work.remaining()
    }

    pub(crate) fn exhausted(&self) -> bool {
        self.work.exhausted()
    }

    #[inline]
    pub(crate) fn charge(&self, units: usize) -> Measure<()> {
        if !self.pass.unwanted() && self.work.charge_by(units) {
            Ok(())
        } else {
            Err(self.exhaustion())
        }
    }

    pub(crate) fn evaluate<T, R>(
        &self,
        ctx: &DecodeContext<'_>,
        run: impl for<'slice> FnOnce(
            EvaluationAdmission<'slice, 'slice>,
        ) -> Result<T, EvaluationFailure<R>>,
    ) -> Measure<T> {
        let result = EvaluationAdmission::Decode(ctx).within_work_slice(&self.work, run);
        if self.work.exhausted() {
            self.note_exhaustion();
        }
        result.map_err(MeasureFailure::from)
    }

    pub(crate) fn evaluate_reusable<T: Keep, R>(
        &self,
        ctx: &DecodeContext<'_>,
        call: Reusable,
        run: impl for<'slice> FnOnce(
            EvaluationAdmission<'slice, 'slice>,
        ) -> Result<T, EvaluationFailure<R>>,
    ) -> Measure<T> {
        let own = self.read().reused.get(&call).copied();
        let known = own.or_else(|| {
            let ahead = self.ahead.as_ref()?;
            let known = ahead.memo.reused.get(&call).copied();
            if known.is_none() {
                ahead.miss(MemoKey::Reused(call));
            }
            known
        });
        if let Some(value) = known.and_then(T::of) {
            return Ok(value);
        }
        let value = self.evaluate(ctx, run)?;
        if self.refused_nothing(ctx) {
            let mut memo = self.write();
            let kept = memo.reused.len() < MAX_REUSED_EVALUATIONS;
            if kept {
                memo.reused.insert(call, value.kept());
            }
            if let Some(ahead) = &self.ahead {
                ahead.keep(Insert::Reused(call, value.kept()), kept);
            }
        }
        Ok(value)
    }

    pub(crate) fn known_canal_frame(
        &self,
        canal: (usize, Placement),
        t: f64,
    ) -> Option<CanalFrame> {
        self.known_column_value(MemoKey::Frame(canal, t.to_bits()), |columns| {
            columns.frame(canal, t.to_bits())
        })
    }

    fn known_column_value<T>(
        &self,
        key: MemoKey,
        find: impl Fn(&ReusedColumns) -> Option<T>,
    ) -> Option<T> {
        let own = find(&self.read().columns);
        own.or_else(|| {
            let ahead = self.ahead.as_ref()?;
            let known = find(&ahead.memo.columns);
            if known.is_none() {
                ahead.miss(key);
            }
            known
        })
    }

    pub(crate) fn keep_canal_frame(&self, canal: (usize, Placement), t: f64, frame: CanalFrame) {
        let mut memo = self.write();
        let reused = &mut memo.columns;
        let position = reused.canal(canal);
        let mut kept = position.is_some();
        if let Some(canal_idx) = position {
            let key = (canal_idx, t.to_bits());
            if !reused.columns.contains_key(&key) {
                if reused.columns.len() >= MAX_REUSED_CANAL_COLUMNS {
                    reused.columns.clear();
                    self.clears.set(self.clears.get() + 1);
                    kept = false;
                }
                reused.columns.insert(key, CanalEntry::Frame(frame));
            }
        }
        if let Some(ahead) = &self.ahead {
            ahead.keep(Insert::Frame(canal, t, frame), kept);
        }
    }

    pub(crate) fn known_canal_column(
        &self,
        canal: (usize, Placement),
        t: f64,
    ) -> Option<CanalColumn> {
        self.known_column_value(MemoKey::Column(canal, t.to_bits()), |columns| {
            columns.column(canal, t.to_bits())
        })
    }

    pub(crate) fn keep_canal_column(&self, canal: (usize, Placement), t: f64, column: CanalColumn) {
        let mut memo = self.write();
        let reused = &mut memo.columns;
        let position = reused.canal(canal);
        let mut kept = position.is_some();
        if let Some(canal_idx) = position {
            let key = (canal_idx, t.to_bits());
            if !reused.columns.contains_key(&key)
                && reused.columns.len() >= MAX_REUSED_CANAL_COLUMNS
            {
                reused.columns.clear();
                self.clears.set(self.clears.get() + 1);
                kept = false;
            }
            reused.columns.insert(key, CanalEntry::Column(column));
        }
        if let Some(ahead) = &self.ahead {
            ahead.keep(Insert::Column(canal, t, Box::new(column)), kept);
        }
    }

    pub(crate) fn known_foot_grid(
        &self,
        canal: (usize, Placement),
        support: usize,
    ) -> Option<FootGrid> {
        self.known_column_value(MemoKey::Grid(canal, support), |columns| {
            columns.grid(canal, support)
        })
    }

    pub(crate) fn keep_foot_grid(&self, canal: (usize, Placement), support: usize, grid: FootGrid) {
        let mut memo = self.write();
        let reused = &mut memo.columns;
        let position = reused.canal(canal);
        if let Some(position) = position {
            reused.grids.insert((position, support), Arc::clone(&grid));
        }
        if let Some(ahead) = &self.ahead {
            ahead.keep(Insert::Grid(canal, support, grid), position.is_some());
        }
    }

    pub(crate) fn refused_nothing(&self, ctx: &DecodeContext<'_>) -> bool {
        !self.work.exhausted() && ctx.resource_refusal().is_none()
    }

    fn note_exhaustion(&self) {
        if self.truncated {
            self.pass.starved.set(true);
        }
    }

    pub(crate) fn exhaustion(&self) -> MeasureFailure {
        self.note_exhaustion();
        MeasureFailure::unavailable(
            UnavailableReason::EvaluationWorkExhausted,
            None,
            "the item's work slice ran out",
        )
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::math::Point2;

    use super::{
        PassAllowance, Reusable, WorkProfile, MAX_FACE_MEASURE_WORK,
        MAX_MEASURE_PASS_WORK_PER_ITEM, MAX_MEASURE_PASS_WORK_PER_ITEM_SERVICE,
        MEASURE_PASS_WORK_FLOOR,
    };
    use crate::failure::MeasureFailure;
    use crate::reason::UnavailableReason;

    #[test]
    fn a_record_is_admitted_only_while_its_missed_values_stay_missing_and_its_units_fit() {
        use std::sync::Arc;

        use crate::canonical::placement::Placement;
        use crate::canonical::surface::canal::FootGrid;
        use crate::test_support::builders::service_context;

        let ctx = service_context();
        let canal = (0, Placement::identity());
        let grid: FootGrid = Arc::from(vec![([0.0, 0.0], None)]);
        let pass = PassAllowance::new(64);
        let slice = pass.face_slice();
        let record = |units: usize| {
            let ahead = PassAllowance::new(1 << 20);
            let memo = slice.memo().read().unwrap();
            let measured = ahead.ahead_slice(&memo, slice.clears());
            assert!(measured.known_foot_grid(canal, 0).is_none());
            measured.charge(units).unwrap();
            measured.keep_foot_grid(canal, 0, Arc::clone(&grid));
            measured.record().unwrap()
        };
        assert!(slice.admits(&ctx, &record(64)));
        assert!(!slice.admits(&ctx, &record(65)));
        let admitted = record(20);
        let stale = record(0);
        assert!(slice.admits(&ctx, &admitted));
        slice.commit(admitted);
        assert_eq!(pass.used(), 20);
        assert!(slice.known_foot_grid(canal, 0).is_some());
        assert!(!slice.admits(&ctx, &stale));
    }

    #[test]
    fn pass_allowance_scales_with_items_above_the_floor() {
        for (profile, per_item) in [
            (WorkProfile::Desktop, MAX_MEASURE_PASS_WORK_PER_ITEM),
            (WorkProfile::Service, MAX_MEASURE_PASS_WORK_PER_ITEM_SERVICE),
        ] {
            assert_eq!(profile.pass_allowance(0), Some(MEASURE_PASS_WORK_FLOOR));
            assert_eq!(
                profile.pass_allowance(3),
                Some(MEASURE_PASS_WORK_FLOOR.max(3 * per_item))
            );
            assert_eq!(profile.pass_allowance(1 << 20), Some((1 << 20) * per_item));
        }
    }

    #[test]
    fn pair_allowance_scales_with_bodies_above_the_floor() {
        use super::{
            COMPARE_PAIR_WORK_FLOOR, MAX_COMPARE_PAIR_WORK_PER_BODY,
            MAX_COMPARE_PAIR_WORK_PER_BODY_SERVICE,
        };
        for (profile, per_body) in [
            (WorkProfile::Desktop, MAX_COMPARE_PAIR_WORK_PER_BODY),
            (WorkProfile::Service, MAX_COMPARE_PAIR_WORK_PER_BODY_SERVICE),
        ] {
            assert_eq!(profile.pair_allowance(2), Some(COMPARE_PAIR_WORK_FLOOR));
            assert_eq!(profile.pair_allowance(1 << 16), Some((1 << 16) * per_body));
            assert_eq!(profile.pair_allowance(usize::MAX), None);
        }
    }

    #[test]
    fn a_local_slice_charges_the_item_and_preserves_its_remaining_work() {
        let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
        let face = pass.face_slice();
        let local = face.local_slice(10);
        local.charge(5).unwrap();
        assert!(local.charge(6).is_err());
        assert_eq!(pass.used(), 5);
        face.charge(10).unwrap();
        assert!(!face.exhausted());
        assert!(!pass.exhausted());
    }

    #[test]
    fn a_face_slice_charges_the_pass() {
        let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
        let face = pass.face_slice();
        face.charge(1000).unwrap();
        assert_eq!(pass.used(), 1000);
        assert!(!pass.exhausted());
    }

    fn pcurve_point(
        admission: cadmpeg_ir::eval::admission::EvaluationAdmission<'_, '_>,
        geometry: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
        t: f64,
    ) -> Result<cadmpeg_ir::units::FinitePoint2, cadmpeg_ir::eval::EvaluationFailure<Point2>> {
        cadmpeg_ir::eval::decode::pcurve_uv(admission, geometry, t)
    }

    fn pcurve_point_tangent(
        admission: cadmpeg_ir::eval::admission::EvaluationAdmission<'_, '_>,
        geometry: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
        t: f64,
    ) -> cadmpeg_ir::eval::PcurvePointTangent {
        cadmpeg_ir::eval::pcurve_point_and_tangent(admission, geometry, t)
    }

    #[test]
    fn a_reused_evaluation_returns_the_same_value_and_charges_nothing() {
        use std::collections::BTreeSet;

        use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};

        use crate::test_support::builders::service_context;

        let poles = PcurveNurbsPoles::from_lanes(
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(0.5, 1.0),
                Point2::new(1.0, 0.0),
            ],
            Some(vec![1.0, 2.0, 1.0]),
        )
        .unwrap();
        let nurbs = PcurveNurbs::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], poles, false).unwrap();
        let geometry = PcurveGeometry::Nurbs { nurbs };
        let address = std::ptr::from_ref(&geometry).addr();
        let calls: [(bool, f64); 7] = [
            (false, 0.25),
            (false, 0.25),
            (true, 0.25),
            (false, 0.75),
            (true, 0.25),
            (false, 0.25),
            (true, 0.75),
        ];
        let ctx = service_context();
        let (fresh, reused) = (
            PassAllowance::new(MAX_FACE_MEASURE_WORK),
            PassAllowance::new(MAX_FACE_MEASURE_WORK),
        );
        let (fresh_slice, reused_slice) = (fresh.face_slice(), reused.face_slice());
        let mut made = BTreeSet::new();
        for (tangent, t) in calls {
            let first = made.insert((tangent, t.to_bits()));
            let before = (fresh.used(), reused.used());
            let (expected, got) = if tangent {
                let run = |admission: cadmpeg_ir::eval::admission::EvaluationAdmission<'_, '_>| {
                    Ok::<_, cadmpeg_ir::eval::EvaluationFailure<Point2>>(pcurve_point_tangent(
                        admission, &geometry, t,
                    ))
                };
                let call = Reusable::PcurvePointTangent(address, t.to_bits());
                (
                    format!("{:?}", fresh_slice.evaluate(&ctx, run)),
                    format!("{:?}", reused_slice.evaluate_reusable(&ctx, call, run)),
                )
            } else {
                let run = |admission: cadmpeg_ir::eval::admission::EvaluationAdmission<'_, '_>| {
                    pcurve_point(admission, &geometry, t)
                };
                let call = Reusable::PcurvePoint(address, t.to_bits());
                (
                    format!("{:?}", fresh_slice.evaluate(&ctx, run)),
                    format!("{:?}", reused_slice.evaluate_reusable(&ctx, call, run)),
                )
            };
            assert_eq!(expected, got);
            let ran = fresh.used() - before.0;
            assert!(ran > 0);
            assert_eq!(reused.used() - before.1, if first { ran } else { 0 });
        }
        assert!(made.len() < calls.len());
    }

    #[test]
    fn a_value_shaped_by_a_refusal_is_not_kept() {
        use crate::test_support::builders::service_context;

        let ctx = service_context();
        let pass = PassAllowance::new(1);
        let slice = pass.face_slice();
        assert!(slice.refused_nothing(&ctx));
        slice.charge(2).unwrap_err();
        assert!(!slice.refused_nothing(&ctx));
    }

    #[test]
    fn an_empty_pass_gives_work_exhausted() {
        let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(0).unwrap());
        let first = pass.face_slice();
        first.charge(MAX_FACE_MEASURE_WORK).unwrap();
        let second = pass.face_slice();
        match second.charge(1) {
            Err(MeasureFailure::Unavailable { reason, .. }) => {
                assert_eq!(reason, UnavailableReason::EvaluationWorkExhausted);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(pass.exhausted());
    }
}
