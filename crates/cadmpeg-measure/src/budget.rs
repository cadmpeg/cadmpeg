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

/// The smallest pair allowance of an ID-free comparison, in body pair
/// evaluations.
const COMPARE_PAIR_WORK_FLOOR: usize = 1 << 20;

/// Pair evaluations of an ID-free comparison per body of both documents
/// under the desktop profile.
// resource-cap: MAX_COMPARE_PAIR_WORK_PER_BODY = N
const MAX_COMPARE_PAIR_WORK_PER_BODY: usize = 1 << 12;

/// Pair evaluations of an ID-free comparison per body of both documents
/// under the service profile.
// resource-cap: MAX_COMPARE_PAIR_WORK_PER_BODY_SERVICE = N
const MAX_COMPARE_PAIR_WORK_PER_BODY_SERVICE: usize = 1 << 8;

/// One face slice: traversal, resolver, regions, quadrature, extents, box and
/// flux of one face.
// resource-cap: MAX_FACE_MEASURE_WORK = 4
const MAX_FACE_MEASURE_WORK: usize = 1 << 26;

/// One edge slice: length and box of one edge.
// resource-cap: MAX_EDGE_MEASURE_WORK = 4
const MAX_EDGE_MEASURE_WORK: usize = 1 << 22;

/// Values of reusable evaluator calls one item slice keeps. A call past the
/// cap runs again each time, with the same value and charge.
// resource-cap: MAX_REUSED_EVALUATIONS = N
const MAX_REUSED_EVALUATIONS: usize = 1 << 16;

/// Canal columns one item slice keeps. At the cap the slice forgets the
/// columns it kept and keeps those it computes next.
// resource-cap: MAX_REUSED_CANAL_COLUMNS = N
const MAX_REUSED_CANAL_COLUMNS: usize = 1 << 15;

/// Distinct canals whose columns one item slice keeps.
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

/// The kind of item a slice of a pass measures.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ItemKind {
    Face,
    Edge,
}

/// The work allowance of one measurement pass.
pub(crate) struct PassAllowance {
    allowance: usize,
    work: WorkBudget,
    starved: Cell<bool>,
    face_limit: usize,
    edge_limit: usize,
    wanted: Option<Wanted>,
}

/// The item a pass measures ahead of a decision, and the last position
/// that decision needs: every position while it is unknown.
struct Wanted {
    position: usize,
    last: Arc<AtomicUsize>,
}

impl PassAllowance {
    /// The measurement pass allowance of `allowance` work units.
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

    /// The allowance in work units.
    pub(crate) const fn allowance(&self) -> usize {
        self.allowance
    }

    /// Work units the pass has used.
    pub(crate) fn used(&self) -> usize {
        self.work.consumed()
    }

    /// Work units still available in this pass.
    pub(crate) fn remaining(&self) -> usize {
        self.work.remaining()
    }

    /// Per-face slice cap of this pass.
    pub(crate) const fn face_limit(&self) -> usize {
        self.face_limit
    }

    /// Per-edge slice cap of this pass.
    pub(crate) const fn edge_limit(&self) -> usize {
        self.edge_limit
    }

    /// Build a standalone pass allowance with explicit item caps, used inside
    /// parallel worker threads before committing total work back to the parent pass.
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

    /// The pass, measuring the item at `position`, with its charges
    /// refused once `position` lies past `last`, the last position a
    /// decision over the items needs.
    pub(crate) fn wanted_up_to(mut self, position: usize, last: Arc<AtomicUsize>) -> Self {
        self.wanted = Some(Wanted { position, last });
        self
    }

    /// Whether the decision that the pass measures ahead of no longer
    /// needs its item.
    fn unwanted(&self) -> bool {
        self.wanted
            .as_ref()
            .is_some_and(|wanted| wanted.position > wanted.last.load(Ordering::Relaxed))
    }

    /// Charge work already executed by a parallel chunk against this pass.
    pub(crate) fn charge_committed(&self, units: usize) -> bool {
        self.work.charge_by(units)
    }

    /// Whether an item ran out because the pass could not pay its slice.
    pub(crate) fn exhausted(&self) -> bool {
        self.starved.get()
    }

    pub(crate) fn face_slice(&self) -> ItemBudget<'_> {
        self.slice(self.face_limit)
    }

    pub(crate) fn edge_slice(&self) -> ItemBudget<'_> {
        self.slice(self.edge_limit)
    }

    /// Per-item slice cap of this pass for `kind`.
    pub(crate) const fn limit(&self, kind: ItemKind) -> usize {
        match kind {
            ItemKind::Face => self.face_limit,
            ItemKind::Edge => self.edge_limit,
        }
    }

    /// The slice of one item of `kind`.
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

    /// A face slice that measures ahead of the item whose slice keeps
    /// `memo` and forgot its columns `clears` times: it reads `memo`, and
    /// records what it charged, the kept values it looked up and missed,
    /// and the values it kept ([`ItemBudget::record`]).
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

/// Top-level item slices alive in this process: the threads that measure an
/// item.
static MEASURING: AtomicUsize = AtomicUsize::new(0);

/// The worker threads of this call that no item measurement uses.
pub(crate) fn idle_threads() -> usize {
    cadmpeg_core::parallelism()
        .checked_sub(MEASURING.load(Ordering::Relaxed))
        .map_or(0, |n| n)
}

/// An evaluator call whose value depends only on what it evaluates and
/// where: the geometry's address and the parameter's bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Reusable {
    /// The parameter-plane point of a pcurve.
    PcurvePoint(usize, u64),
    /// The parameter-plane point and tangent of a pcurve, from one
    /// evaluation.
    PcurvePointTangent(usize, u64),
}

/// The value of a reusable call that an item slice keeps.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Kept {
    Point(FinitePoint2),
    PointTangent(PcurvePointTangent),
}

/// A value an item slice can keep for a reusable call.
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

/// The capped work slice of one face or edge.
pub(crate) struct ItemBudget<'pass> {
    work: WorkBudget,
    truncated: bool,
    pass: &'pass PassAllowance,
    /// Values computed under this slice, with the work each charged.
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

/// The values an item slice keeps, with the work each charged.
#[derive(Default)]
pub(crate) struct Memo {
    /// Values of reusable calls.
    reused: FastMap<Reusable, (Kept, usize)>,
    /// Canal columns and foot grids.
    columns: ReusedColumns,
}

/// A value an item slice keeps, by the identity of what it evaluates.
#[derive(Clone, Copy, PartialEq)]
enum MemoKey {
    Reused(Reusable),
    Frame((usize, Placement), u64),
    Column((usize, Placement), u64),
    Grid((usize, Placement), usize),
}

/// A value an item slice kept, with the work it charged.
enum Insert {
    Reused(Reusable, Kept, usize),
    Frame((usize, Placement), f64, CanalFrame, usize),
    Column(
        (usize, Placement),
        f64,
        Box<CanalColumn>,
        usize,
        Option<usize>,
    ),
    Grid((usize, Placement), usize, FootGrid, usize),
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

/// What a slice that measures ahead of an item reads and records.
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

/// What one computation under a slice that measured ahead of an item
/// charged and kept, which the item's slice commits in place of running it
/// ([`ItemBudget::admits`], [`ItemBudget::commit`]).
pub(crate) struct Record {
    units: usize,
    clears: usize,
    missed: Vec<MemoKey>,
    kept: Vec<Insert>,
    diverged: bool,
}

/// Cached canal frame or full column at one spine parameter.
#[derive(Clone, Copy)]
enum CanalEntry {
    Frame {
        frame: CanalFrame,
        units: usize,
    },
    Column {
        column: CanalColumn,
        total_units: usize,
        frame_units: Option<usize>,
    },
}

/// The canal columns an item slice keeps: each canal by its blend and body
/// placement, each column by its canal and the bits of its spine parameter,
/// and each support foot grid by its canal and support.
#[derive(Default)]
struct ReusedColumns {
    canals: Vec<(usize, Placement)>,
    columns: FastMap<(usize, u64), CanalEntry>,
    grids: FastMap<(usize, usize), (FootGrid, usize)>,
}

impl ReusedColumns {
    fn column(&self, canal: (usize, Placement), t: u64) -> Option<(CanalColumn, usize)> {
        let canal = self.canals.iter().position(|known| *known == canal)?;
        match self.columns.get(&(canal, t)).copied()? {
            CanalEntry::Column {
                column,
                total_units,
                ..
            } => Some((column, total_units)),
            CanalEntry::Frame { .. } => None,
        }
    }

    fn frame(&self, canal: (usize, Placement), t: u64) -> Option<(CanalFrame, usize)> {
        let canal = self.canals.iter().position(|known| *known == canal)?;
        match self.columns.get(&(canal, t)).copied()? {
            CanalEntry::Frame { frame, units } => Some((frame, units)),
            CanalEntry::Column {
                column,
                frame_units: Some(units),
                ..
            } => Some((column.centre(), units)),
            CanalEntry::Column {
                frame_units: None, ..
            } => None,
        }
    }

    fn grid(&self, canal: (usize, Placement), support: usize) -> Option<(FootGrid, usize)> {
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

    /// The position of `canal`, added while fewer than
    /// [`MAX_REUSED_CANALS`] are kept.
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
    /// A local allowance charged to this item.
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

    /// The values this slice keeps, which slices on other threads read
    /// while it keeps none.
    pub(crate) const fn memo(&self) -> &RwLock<Memo> {
        &self.memo
    }

    /// Times this slice forgot the canal columns it kept.
    pub(crate) fn clears(&self) -> usize {
        self.clears.get()
    }

    fn read(&self) -> RwLockReadGuard<'_, Memo> {
        self.memo.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, Memo> {
        self.memo.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// What this slice, measuring ahead of an item, charged and kept.
    /// `None` for a slice that does not measure ahead, or that refused a
    /// charge.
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

    /// Whether running the computation `record` records on this slice, now,
    /// would charge what it records, refuse nothing and keep what it
    /// records: every value the computation looked up and missed is still
    /// missing here, this slice forgot no column since the record's memos,
    /// keeps every value it records without forgetting any, and can pay
    /// its units.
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

    /// Charge and keep what `record` records, which [`Self::admits`]
    /// admitted.
    pub(crate) fn commit(&self, record: Record) {
        // discarded-value: `admits` checked that the slice can pay the units.
        let _ = self.work.charge_by(record.units);
        for insert in record.kept {
            match insert {
                Insert::Reused(call, value, units) => {
                    self.write().reused.insert(call, (value, units));
                }
                Insert::Frame(canal, t, frame, units) => {
                    self.keep_canal_frame(canal, t, frame, units);
                }
                Insert::Column(canal, t, column, units, frame_units) => {
                    self.keep_canal_column(canal, t, *column, units, frame_units);
                }
                Insert::Grid(canal, support, grid, units) => {
                    self.keep_foot_grid(canal, support, grid, units);
                }
            }
        }
    }

    /// The item's work slice, for an evaluator that charges it directly.
    pub(crate) const fn slice(&self) -> &WorkBudget {
        &self.work
    }

    /// Work units a charge can still use.
    pub(crate) fn remaining(&self) -> usize {
        self.work.remaining()
    }

    /// Whether the slice refused a charge.
    pub(crate) fn exhausted(&self) -> bool {
        self.work.exhausted()
    }

    /// Charge `units` of work, or report the item's slice exhausted. A pass
    /// whose item is no longer needed refuses every charge.
    #[inline]
    pub(crate) fn charge(&self, units: usize) -> Measure<()> {
        if !self.pass.unwanted() && self.work.charge_by(units) {
            Ok(())
        } else {
            Err(self.exhaustion())
        }
    }

    /// Run one evaluator call under the item slice. A session refusal behind
    /// it propagates.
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

    /// Run one reusable evaluator call under the item slice. A call this
    /// slice made before returns its value again and charges the work it
    /// charged, when the slice can pay that work; otherwise it runs again.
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
        if let Some((value, units)) = known.and_then(|(kept, units)| Some((T::of(kept)?, units))) {
            if self.repay(ctx, units) {
                return Ok(value);
            }
        }
        let (result, units) = self.charged(ctx, || self.evaluate(ctx, run));
        if let (Ok(value), Some(units)) = (&result, units) {
            let mut memo = self.write();
            let kept = memo.reused.len() < MAX_REUSED_EVALUATIONS;
            if kept {
                memo.reused.insert(call, (value.kept(), units));
            }
            if let Some(ahead) = &self.ahead {
                ahead.keep(Insert::Reused(call, value.kept(), units), kept);
            }
        }
        result
    }

    /// The section frame of the canal of blend `blend` under `placement` at
    /// spine parameter `t` that this slice kept, charging the work it
    /// charged.
    pub(crate) fn known_canal_frame(
        &self,
        ctx: &DecodeContext<'_>,
        canal: (usize, Placement),
        t: f64,
    ) -> Option<CanalFrame> {
        let own = self.read().columns.frame(canal, t.to_bits());
        let (frame, units) = own.or_else(|| {
            let ahead = self.ahead.as_ref()?;
            let known = ahead.memo.columns.frame(canal, t.to_bits());
            if known.is_none() {
                ahead.miss(MemoKey::Frame(canal, t.to_bits()));
            }
            known
        })?;
        self.repay(ctx, units).then_some(frame)
    }

    /// Keep `frame`, the section frame of the canal of `canal` at spine
    /// parameter `t`, whose computation charged `units`.
    pub(crate) fn keep_canal_frame(
        &self,
        canal: (usize, Placement),
        t: f64,
        frame: CanalFrame,
        units: usize,
    ) {
        let mut memo = self.write();
        let reused = &mut memo.columns;
        let position = reused.canal(canal);
        let mut kept = position.is_some();
        if let Some(canal_idx) = position {
            let key = (canal_idx, t.to_bits());
            match reused.columns.get_mut(&key) {
                Some(CanalEntry::Column { frame_units, .. }) => {
                    if frame_units.is_none() {
                        *frame_units = Some(units);
                    }
                }
                Some(CanalEntry::Frame { .. }) => {}
                None => {
                    if reused.columns.len() >= MAX_REUSED_CANAL_COLUMNS {
                        reused.columns.clear();
                        self.clears.set(self.clears.get() + 1);
                        kept = false;
                    }
                    reused
                        .columns
                        .insert(key, CanalEntry::Frame { frame, units });
                }
            }
        }
        if let Some(ahead) = &self.ahead {
            ahead.keep(Insert::Frame(canal, t, frame, units), kept);
        }
    }

    /// The column of the canal of blend `blend` under `placement` at spine
    /// parameter `t` that this slice kept, charging the work it charged.
    /// `None`, charging nothing, when the slice kept no such column or
    /// cannot pay that work: the column is then computed again.
    pub(crate) fn known_canal_column(
        &self,
        ctx: &DecodeContext<'_>,
        (blend, placement): (usize, Placement),
        t: f64,
    ) -> Option<CanalColumn> {
        let canal = (blend, placement);
        let own = self.read().columns.column(canal, t.to_bits());
        let (column, units) = own.or_else(|| {
            let ahead = self.ahead.as_ref()?;
            let known = ahead.memo.columns.column(canal, t.to_bits());
            if known.is_none() {
                ahead.miss(MemoKey::Column(canal, t.to_bits()));
            }
            known
        })?;
        self.repay(ctx, units).then_some(column)
    }

    /// Keep `column`, the column of the canal of blend `blend` under
    /// `placement` at spine parameter `t`, whose computation charged
    /// `units` as [`Self::charged`] records them.
    pub(crate) fn keep_canal_column(
        &self,
        (blend, placement): (usize, Placement),
        t: f64,
        column: CanalColumn,
        units: usize,
        frame_units: Option<usize>,
    ) {
        let mut memo = self.write();
        let reused = &mut memo.columns;
        let position = reused.canal((blend, placement));
        let mut kept = position.is_some();
        if let Some(canal) = position {
            let key = (canal, t.to_bits());
            let existing_frame_units = match reused.columns.get(&key) {
                Some(CanalEntry::Frame { units, .. }) => Some(*units),
                Some(CanalEntry::Column { frame_units, .. }) => *frame_units,
                None => None,
            };
            let merged_frame_units = frame_units.or(existing_frame_units);
            if !reused.columns.contains_key(&key)
                && reused.columns.len() >= MAX_REUSED_CANAL_COLUMNS
            {
                reused.columns.clear();
                self.clears.set(self.clears.get() + 1);
                kept = false;
            }
            reused.columns.insert(
                key,
                CanalEntry::Column {
                    column,
                    total_units: units,
                    frame_units: merged_frame_units,
                },
            );
        }
        if let Some(ahead) = &self.ahead {
            ahead.keep(
                Insert::Column((blend, placement), t, Box::new(column), units, frame_units),
                kept,
            );
        }
    }

    /// The foot grid of support `support` of the canal of blend `blend`
    /// under `placement` that this slice kept, charging the work it charged.
    /// `None`, charging nothing, when the slice kept no such grid or cannot
    /// pay that work: the grid is then evaluated again.
    pub(crate) fn known_foot_grid(
        &self,
        ctx: &DecodeContext<'_>,
        canal: (usize, Placement),
        support: usize,
    ) -> Option<FootGrid> {
        let own = self.read().columns.grid(canal, support);
        let (grid, units) = own.or_else(|| {
            let ahead = self.ahead.as_ref()?;
            let known = ahead.memo.columns.grid(canal, support);
            if known.is_none() {
                ahead.miss(MemoKey::Grid(canal, support));
            }
            known
        })?;
        self.repay(ctx, units).then_some(grid)
    }

    /// Keep `grid`, the foot grid of support `support` of the canal of blend
    /// `blend` under `placement`, whose evaluation charged `units` as
    /// [`Self::charged`] records them.
    pub(crate) fn keep_foot_grid(
        &self,
        canal: (usize, Placement),
        support: usize,
        grid: FootGrid,
        units: usize,
    ) {
        let mut memo = self.write();
        let reused = &mut memo.columns;
        let position = reused.canal(canal);
        if let Some(position) = position {
            reused
                .grids
                .insert((position, support), (Arc::clone(&grid), units));
        }
        if let Some(ahead) = &self.ahead {
            ahead.keep(
                Insert::Grid(canal, support, grid, units),
                position.is_some(),
            );
        }
    }

    /// Run `compute` under this slice, with the work units it charged when
    /// they can be repaid in place of running it again: no charge was
    /// refused and the session is not refused.
    ///
    /// Every charge under an item slice debits the slice and the counters
    /// it was drawn from, directly or through an evaluator slice that is
    /// capped at their remainder and exhausts this slice when it runs out.
    /// A run that refused nothing therefore made charges that sum to the
    /// units returned, and a later run from any state that can pay them
    /// makes the same charges and returns the same value. A local slice
    /// can run out and leave this slice usable, so a computation that draws
    /// one is not run through here.
    pub(crate) fn charged<T>(
        &self,
        ctx: &DecodeContext<'_>,
        compute: impl FnOnce() -> T,
    ) -> (T, Option<usize>) {
        let before = self.work.consumed();
        let value = compute();
        let repayable = !self.work.exhausted() && ctx.resource_refusal().is_none();
        (value, repayable.then(|| self.work.consumed() - before))
    }

    /// Charge `units` recorded by [`Self::charged`] when this slice and
    /// every counter it was drawn from can pay all of them, which leaves
    /// them where running the computation again would. Returns false,
    /// charging nothing, when they cannot: the computation then runs
    /// again and is refused where it would be.
    pub(crate) fn repay(&self, ctx: &DecodeContext<'_>, units: usize) -> bool {
        let remaining = self.work.remaining();
        ctx.resource_refusal().is_none()
            && remaining > 0
            && units <= remaining
            && self.work.charge_by(units)
    }

    fn note_exhaustion(&self) {
        if self.truncated {
            self.pass.starved.set(true);
        }
    }

    /// The failure of a step that the item's slice stopped.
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
            assert!(measured.known_foot_grid(&ctx, canal, 0).is_none());
            measured.charge(units).unwrap();
            measured.keep_foot_grid(canal, 0, Arc::clone(&grid), units);
            measured.record().unwrap()
        };
        assert!(slice.admits(&ctx, &record(64)));
        assert!(!slice.admits(&ctx, &record(65)));
        let admitted = record(20);
        let stale = record(0);
        assert!(slice.admits(&ctx, &admitted));
        slice.commit(admitted);
        assert_eq!(pass.used(), 20);
        assert!(slice.known_foot_grid(&ctx, canal, 0).is_some());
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

    /// One pcurve point evaluation at `t`.
    fn pcurve_point(
        admission: cadmpeg_ir::eval::admission::EvaluationAdmission<'_, '_>,
        geometry: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
        t: f64,
    ) -> Result<cadmpeg_ir::units::FinitePoint2, cadmpeg_ir::eval::EvaluationFailure<Point2>> {
        cadmpeg_ir::eval::decode::pcurve_uv(admission, geometry, t)
    }

    /// One pcurve point and tangent evaluation at `t`.
    fn pcurve_point_tangent(
        admission: cadmpeg_ir::eval::admission::EvaluationAdmission<'_, '_>,
        geometry: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
        t: f64,
    ) -> cadmpeg_ir::eval::PcurvePointTangent {
        cadmpeg_ir::eval::pcurve_point_and_tangent(admission, geometry, t)
    }

    #[test]
    fn a_reused_evaluation_charges_and_refuses_as_running_it_again() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};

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
        let calls = [
            (false, 0.25),
            (false, 0.25),
            (true, 0.25),
            (false, 0.75),
            (true, 0.25),
            (false, 0.25),
            (true, 0.75),
        ];
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
        let ample = PassAllowance::new(MAX_FACE_MEASURE_WORK);
        let slice = ample.face_slice();
        for (tangent, t) in calls {
            if tangent {
                slice
                    .evaluate(&ctx, |admission| {
                        Ok::<_, cadmpeg_ir::eval::EvaluationFailure<Point2>>(pcurve_point_tangent(
                            admission, &geometry, t,
                        ))
                    })
                    .unwrap();
            } else {
                slice
                    .evaluate(&ctx, |admission| pcurve_point(admission, &geometry, t))
                    .unwrap();
            }
        }
        let total = ample.used();
        assert!(total > calls.len());
        let mut reuses = 0;
        for allowance in 0..=total + 1 {
            let (fresh, reused) = (PassAllowance::new(allowance), PassAllowance::new(allowance));
            let (fresh_slice, reused_slice) = (fresh.face_slice(), reused.face_slice());
            for (tangent, t) in calls {
                let mut ran = false;
                let (expected, got) = if tangent {
                    let call = Reusable::PcurvePointTangent(address, t.to_bits());
                    let expected = fresh_slice.evaluate(&ctx, |admission| {
                        Ok::<_, cadmpeg_ir::eval::EvaluationFailure<Point2>>(pcurve_point_tangent(
                            admission, &geometry, t,
                        ))
                    });
                    let got = reused_slice.evaluate_reusable(&ctx, call, |admission| {
                        ran = true;
                        Ok::<_, cadmpeg_ir::eval::EvaluationFailure<Point2>>(pcurve_point_tangent(
                            admission, &geometry, t,
                        ))
                    });
                    (format!("{expected:?}"), format!("{got:?}"))
                } else {
                    let call = Reusable::PcurvePoint(address, t.to_bits());
                    let expected = fresh_slice
                        .evaluate(&ctx, |admission| pcurve_point(admission, &geometry, t));
                    let got = reused_slice.evaluate_reusable(&ctx, call, |admission| {
                        ran = true;
                        pcurve_point(admission, &geometry, t)
                    });
                    (format!("{expected:?}"), format!("{got:?}"))
                };
                reuses += usize::from(!ran);
                assert_eq!(expected, got, "{allowance}");
                assert_eq!(
                    (fresh.used(), fresh_slice.exhausted(), fresh.exhausted()),
                    (reused.used(), reused_slice.exhausted(), reused.exhausted()),
                    "{allowance}"
                );
            }
        }
        assert!(reuses > 0);
    }

    #[test]
    fn repaid_work_leaves_the_pass_where_running_again_would() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
        let compute = |slice: &super::ItemBudget<'_>| -> Result<usize, String> {
            for units in [3, 4, 2] {
                slice
                    .charge(units)
                    .map_err(|failure| format!("{failure:?}"))?;
            }
            Ok(9)
        };
        let recorder = PassAllowance::new(MAX_FACE_MEASURE_WORK);
        let slice = recorder.face_slice();
        let (value, units) = slice.charged(&ctx, || compute(&slice));
        assert_eq!((value, units), (Ok(9), Some(9)));
        for allowance in 0..=20 {
            let (fresh, reused) = (PassAllowance::new(allowance), PassAllowance::new(allowance));
            let (fresh_slice, reused_slice) = (fresh.face_slice(), reused.face_slice());
            for _ in 0..2 {
                let expected = compute(&fresh_slice);
                let got = if reused_slice.repay(&ctx, 9) {
                    Ok(9)
                } else {
                    compute(&reused_slice)
                };
                assert_eq!(expected, got, "{allowance}");
                assert_eq!(
                    (fresh.used(), fresh_slice.exhausted(), fresh.exhausted()),
                    (reused.used(), reused_slice.exhausted(), reused.exhausted()),
                    "{allowance}"
                );
            }
        }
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
