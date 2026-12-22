// SPDX-License-Identifier: Apache-2.0
//! Loop integrals over one boundary piece that evaluate the nodes of the
//! panels their subdivision splits next on worker threads.
//!
//! The subdivision splits the same panels and reads its nodes in the same
//! order as it does on one thread. A node evaluated ahead runs on a context
//! resumed from a checkpoint of the decode context, under a slice of its
//! own that reads the values the item slice keeps and records what it
//! charged and kept. When the subdivision reaches the node, the item slice
//! takes the node's value, charges and kept values only where evaluating
//! the node there would give them ([`ItemBudget::admits`]) and the decode
//! context accepts the node's resource operations; otherwise it evaluates
//! the node itself. A node's value depends only on its parameter, so every
//! thread count gives the same values, charges, refusals and kept values.
//!
//! [`ItemBudget::admits`]: crate::budget::ItemBudget::admits

use std::cell::RefCell;
use std::collections::HashSet;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock};
use std::thread::Scope;

use cadmpeg_core::decode::{DecodeArena, DecodeCheckpoint, DecodeTrace};
use cadmpeg_ir::index::{FastBuildHasher, ModelIndex};

use crate::boundary::piece::{Piece, Sample};
use crate::budget::{idle_threads, Memo, PassAllowance, Record};
use crate::canonical::surface::Chart;
use crate::context::Eval;
use crate::failure::Measure;
use crate::quadrature::{gauss_kronrod_nodes, integrate_ahead, Ahead, Integral, Target};
use crate::{fast_map, FastMap};

/// Splits of one integral before it evaluates nodes ahead: an integral that
/// converges sooner keeps to its own thread.
const SPLITS_IN_ORDER: usize = 64;

/// Earlier ahead wakeup for expensive canal and procedural charts so idle
/// cores help clear stragglers immediately.
const CANAL_SPLITS_IN_ORDER: usize = 2;

/// Nodes one evaluation ahead gives each thread.
const NODES_PER_THREAD: usize = 8;

/// The stack of a thread that evaluates nodes ahead.
const WORKER_STACK_BYTES: usize = 8 << 20;

/// The order in which one rule application reads the nodes of
/// [`gauss_kronrod_nodes`]: the centre, then each pair from the ends in.
const RULE_ORDER: [usize; 15] = [7, 0, 14, 1, 13, 2, 12, 3, 11, 4, 10, 5, 9, 6, 8];

/// When a piece integral evaluates nodes ahead, and on how many threads.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Schedule {
    /// Splits the integral makes before it evaluates nodes ahead.
    pub(crate) splits_in_order: usize,
    /// Threads that evaluate nodes ahead besides the integral's own.
    pub(crate) idle: usize,
}

impl Schedule {
    fn now_for(expensive_chart: bool) -> Self {
        #[cfg(test)]
        if let Some(schedule) = tally::FORCED.get() {
            return schedule;
        }
        Self {
            splits_in_order: if expensive_chart {
                CANAL_SPLITS_IN_ORDER
            } else {
                SPLITS_IN_ORDER
            },
            idle: idle_threads(),
        }
    }
}

/// The value at one node of a loop integral over a piece, from the piece's
/// sample there.
pub(crate) type Node<'n, const N: usize> =
    dyn Fn(&Eval<'_, '_>, f64, Sample) -> Measure<[f64; N]> + Sync + 'n;

/// One node evaluated ahead.
struct Evaluated<const N: usize> {
    value: [f64; N],
    record: Record,
    /// The unshifted sample the piece keeps from the node.
    sample: Option<Sample>,
    trace: DecodeTrace,
}

/// `∫ node(t, piece(t)) dt` over the piece from `t0` to `t1`, across
/// `breaks`, to `target`.
pub(crate) fn integrate_piece<const N: usize>(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    piece: &Piece<'_>,
    breaks: &[f64],
    target: Target<N>,
    node: &Node<'_, N>,
) -> Measure<Integral<N>> {
    let evaluated: RefCell<FastMap<u64, Evaluated<N>>> = RefCell::new(fast_map());
    let mut charge = |units| eval.charge(units);
    let mut at = |t: f64| -> Measure<[f64; N]> {
        let ahead = evaluated.borrow_mut().remove(&t.to_bits());
        if let Some(value) = ahead.and_then(|ahead| take(eval, piece, t, ahead)) {
            return Ok(value);
        }
        node(eval, t, piece.sample(eval, chart, t)?)
    };
    let job = Job {
        index: eval.index,
        chart,
        piece,
        node,
        memo: eval.work.memo(),
    };
    let board = Board::default();
    std::thread::scope(|scope| {
        let mut reader = Reader {
            eval,
            job: &job,
            board: &board,
            scope,
            threads: 0,
            evaluated: &evaluated,
            tried: HashSet::default(),
            expensive_chart: matches!(chart, Chart::Canal(_) | Chart::Procedural(_)),
        };
        let integral = integrate_ahead(
            &mut charge,
            &mut at,
            &mut reader,
            piece.t0,
            piece.t1,
            breaks,
            target,
        );
        board.close();
        integral
    })
}

/// The value of the node at `t` evaluated ahead as `ahead`, charged and kept
/// by the item slice; `None`, changing nothing, where evaluating the node on
/// the item slice now could differ.
fn take<const N: usize>(
    eval: &Eval<'_, '_>,
    piece: &Piece<'_>,
    t: f64,
    ahead: Evaluated<N>,
) -> Option<[f64; N]> {
    if piece.keeps_sample(t)
        || !eval.work.admits(eval.ctx, &ahead.record)
        || !eval.ctx.accept_trace(&ahead.trace)
    {
        return None;
    }
    eval.work.commit(ahead.record);
    #[cfg(test)]
    tally::add(|tally| tally.committed += 1);
    if let Some(sample) = ahead.sample {
        piece.keep_sample(t, sample);
    }
    Some(ahead.value)
}

/// What every node of one piece integral reads.
struct Job<'j, 'ir, const N: usize> {
    index: &'j ModelIndex<'ir>,
    chart: &'j Chart<'j>,
    piece: &'j Piece<'j>,
    node: &'j Node<'j, N>,
    /// The values the item slice keeps.
    memo: &'j RwLock<Memo>,
}

/// What the nodes of one batch are evaluated from: a checkpoint of the
/// decode context, the item slice's remaining work and its column clears.
struct Origin {
    checkpoint: DecodeCheckpoint,
    limit: usize,
    clears: usize,
}

impl<const N: usize> Job<'_, '_, N> {
    /// The node at `t` evaluated from `origin`.
    fn evaluate(&self, origin: &Origin, t: f64) -> Option<Evaluated<N>> {
        let arena = DecodeArena::new();
        let ctx = origin.checkpoint.resume(&arena);
        let memo = self.memo.read().unwrap_or_else(PoisonError::into_inner);
        let pass = PassAllowance::with_limits(origin.limit, origin.limit, origin.limit);
        let slice = pass.ahead_slice(&memo, origin.clears);
        let eval = Eval {
            ctx: &ctx,
            index: self.index,
            work: &slice,
        };
        let evaluated = (|| {
            let (sample, kept) = self.piece.sample_ahead(&eval, self.chart, t).ok()?;
            let value = (self.node)(&eval, t, sample).ok()?;
            Some((value, slice.record()?, kept))
        })();
        let trace = ctx.take_trace();
        let (value, record, sample) = evaluated?;
        Some(Evaluated {
            value,
            record,
            sample,
            trace,
        })
    }
}

/// The nodes of one evaluation ahead, and the threads that evaluate them.
struct Board<const N: usize> {
    state: Mutex<Batch<N>>,
    /// Signals a new batch, or the end of the integral.
    posted: Condvar,
    /// Signals the last node of a batch evaluated.
    finished: Condvar,
}

impl<const N: usize> Default for Board<N> {
    fn default() -> Self {
        Self {
            state: Mutex::new(Batch {
                number: 0,
                origin: None,
                nodes: Vec::new(),
                evaluated: Vec::new(),
                next: 0,
                running: 0,
                seats: 0,
                closed: false,
            }),
            posted: Condvar::new(),
            finished: Condvar::new(),
        }
    }
}

/// One batch of nodes.
struct Batch<const N: usize> {
    /// The batch's number; 0 before the first.
    number: usize,
    origin: Option<Arc<Origin>>,
    nodes: Vec<f64>,
    evaluated: Vec<Option<Evaluated<N>>>,
    /// The next node to claim.
    next: usize,
    /// Nodes claimed and not yet evaluated.
    running: usize,
    /// Worker threads that may still join the batch.
    seats: usize,
    closed: bool,
}

impl<const N: usize> Board<N> {
    fn lock(&self) -> MutexGuard<'_, Batch<N>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close(&self) {
        self.lock().closed = true;
        self.posted.notify_all();
    }

    /// Evaluate the unclaimed nodes of the current batch, one claim at a
    /// time, until none is left.
    fn drain<'b>(
        &'b self,
        job: &Job<'_, '_, N>,
        mut batch: MutexGuard<'b, Batch<N>>,
    ) -> MutexGuard<'b, Batch<N>> {
        while batch.next < batch.nodes.len() {
            let Some(origin) = batch.origin.clone() else {
                break;
            };
            let position = batch.next;
            let t = batch.nodes[position];
            batch.next += 1;
            batch.running += 1;
            drop(batch);
            let evaluated = std::panic::catch_unwind(AssertUnwindSafe(|| job.evaluate(&origin, t)))
                .ok()
                .flatten();
            batch = self.lock();
            batch.evaluated[position] = evaluated;
            batch.running -= 1;
        }
        if batch.running == 0 {
            self.finished.notify_all();
        }
        batch
    }

    /// The loop of one worker thread: join each batch that has a seat left.
    fn work(&self, job: &Job<'_, '_, N>) {
        let mut seen = 0;
        let mut batch = self.lock();
        loop {
            while !batch.closed && (batch.number == seen || batch.seats == 0) {
                batch = self
                    .posted
                    .wait(batch)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            if batch.closed {
                return;
            }
            seen = batch.number;
            batch.seats -= 1;
            batch = self.drain(job, batch);
        }
    }
}

/// The nodes a piece integral evaluates ahead.
struct Reader<'r, 's, 'env, 'ctx, 'ir, 'm, const N: usize> {
    eval: &'r Eval<'ctx, 'ir>,
    job: &'env Job<'env, 'm, N>,
    board: &'env Board<N>,
    scope: &'s Scope<'s, 'env>,
    /// Worker threads started.
    threads: usize,
    evaluated: &'r RefCell<FastMap<u64, Evaluated<N>>>,
    /// The nodes evaluated ahead or left to the subdivision.
    tried: HashSet<u64, FastBuildHasher>,
    /// Whether the underlying chart uses the earlier ahead wakeup threshold.
    expensive_chart: bool,
}

impl<const N: usize> Ahead for Reader<'_, '_, '_, '_, '_, '_, N> {
    fn panels(&mut self, splits: usize, a: f64, b: f64) -> Option<usize> {
        let schedule = Schedule::now_for(self.expensive_chart);
        if splits < schedule.splits_in_order {
            return None;
        }
        let first = a.midpoint(a.midpoint(b));
        if self.tried.contains(&first.to_bits()) {
            return None;
        }
        let threads = schedule.idle + 1;
        (threads > 1).then(|| (threads * NODES_PER_THREAD).div_ceil(2 * RULE_ORDER.len()))
    }

    fn evaluate(&mut self, panels: &[[f64; 2]]) {
        let mut nodes = Vec::with_capacity(panels.len() * 2 * RULE_ORDER.len());
        for &[a, b] in panels {
            let middle = a.midpoint(b);
            if middle <= a || middle >= b {
                continue;
            }
            for [low, high] in [[a, middle], [middle, b]] {
                let at = gauss_kronrod_nodes(low, high);
                for index in RULE_ORDER {
                    let t = at[index];
                    if self.tried.insert(t.to_bits()) && !self.job.piece.keeps_sample(t) {
                        nodes.push(t);
                    }
                }
            }
        }
        let Some(ahead) = nodes.len().checked_sub(1) else {
            return;
        };
        let workers = Schedule::now_for(self.expensive_chart).idle.min(ahead);
        if workers == 0 {
            return;
        }
        let (job, board) = (self.job, self.board);
        while self.threads < workers {
            let spawned = std::thread::Builder::new()
                .stack_size(WORKER_STACK_BYTES)
                .spawn_scoped(self.scope, move || board.work(job));
            if spawned.is_err() {
                break;
            }
            self.threads += 1;
            #[cfg(test)]
            tally::add(|tally| tally.spawned += 1);
        }
        let count = nodes.len();
        #[cfg(test)]
        tally::add(|tally| {
            tally.batches += 1;
            tally.evaluated += count;
        });
        let mut batch = board.lock();
        batch.number += 1;
        batch.origin = Some(Arc::new(Origin {
            checkpoint: self.eval.ctx.checkpoint(),
            limit: self.eval.work.remaining(),
            clears: self.eval.work.clears(),
        }));
        batch.nodes = nodes;
        batch.evaluated = std::iter::repeat_with(|| None).take(count).collect();
        batch.next = 0;
        batch.running = 0;
        batch.seats = workers.min(self.threads);
        board.posted.notify_all();
        batch = board.drain(job, batch);
        while batch.running > 0 {
            batch = board
                .finished
                .wait(batch)
                .unwrap_or_else(PoisonError::into_inner);
        }
        batch.seats = 0;
        batch.origin = None;
        let nodes = std::mem::take(&mut batch.nodes);
        let results = std::mem::take(&mut batch.evaluated);
        drop(batch);
        let mut evaluated = self.evaluated.borrow_mut();
        for (t, ahead) in nodes.into_iter().zip(results) {
            if let Some(ahead) = ahead {
                evaluated.insert(t.to_bits(), ahead);
            }
        }
    }
}

/// What the piece integrals of the current thread evaluated ahead.
#[cfg(test)]
pub(crate) mod tally {
    use std::cell::Cell;

    use super::Schedule;

    thread_local! {
        /// The schedule of every piece integral of the thread.
        pub(crate) static FORCED: Cell<Option<Schedule>> = const { Cell::new(None) };
        pub(crate) static TALLY: Cell<Tally> = const { Cell::new(Tally::ZERO) };
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct Tally {
        pub(crate) batches: usize,
        pub(crate) evaluated: usize,
        pub(crate) committed: usize,
        pub(crate) spawned: usize,
    }

    impl Tally {
        const ZERO: Self = Self {
            batches: 0,
            evaluated: 0,
            committed: 0,
            spawned: 0,
        };
    }

    pub(crate) fn add(change: impl FnOnce(&mut Tally)) {
        let mut tally = TALLY.get();
        change(&mut tally);
        TALLY.set(tally);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock};

    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::math::{Point3, Vector3};

    use super::{integrate_piece, Batch, Board, Evaluated, Job, Origin, Schedule};
    use crate::boundary::piece::Piece;
    use crate::budget::PassAllowance;
    use crate::canonical::surface::{Chart, PlaneChart};
    use crate::context::Eval;
    use crate::quadrature::Target;
    use crate::test_support::ahead::{scheduled, IN_ORDER, ONE_THREAD};
    use crate::test_support::builders::service_context;

    fn unit_plane_segment() -> (Chart<'static>, Piece<'static>) {
        let chart = Chart::Plane(PlaneChart {
            origin: Point3::new(0.0, 0.0, 0.0),
            eu: Vector3::new(1.0, 0.0, 0.0),
            ev: Vector3::new(0.0, 1.0, 0.0),
            h: 1.0,
        });
        let piece = Piece::segment([0.0, 0.0], [1.0, 1.0], Point3::new(0.0, 0.0, 0.0), false);
        (chart, piece)
    }

    #[test]
    fn integrate_piece_matches_in_order_across_schedules_and_allowances() {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let index = ModelIndex::build(&ir);
        let (chart, piece) = unit_plane_segment();
        let target = Target::outer([1.0, 1.0]);
        let node = |eval: &Eval<'_, '_>, t: f64, _| {
            eval.charge(7)?;
            Ok([(30.0 * t).sin(), (17.0 * t).cos()])
        };
        let run = |allowance: usize, schedule: Schedule| {
            let ctx = service_context();
            let pass = PassAllowance::new(allowance);
            let slice = pass.face_slice();
            let eval = Eval {
                ctx: &ctx,
                index: &index,
                work: &slice,
            };
            let (integral, tally) = scheduled(schedule, || {
                integrate_piece(&eval, &chart, &piece, &[], target, &node)
            });
            (
                format!("{integral:?}"),
                pass.used(),
                slice.exhausted(),
                pass.exhausted(),
                tally,
            )
        };
        let (expected, full, ex_s, ex_p, in_order_tally) = run(usize::MAX, IN_ORDER);
        assert!(expected.starts_with("Ok"), "{expected}");
        assert_eq!(in_order_tally, super::tally::Tally::default());
        let one_thread = run(usize::MAX, ONE_THREAD);
        assert_eq!(
            (one_thread.0, one_thread.1, one_thread.2, one_thread.3),
            (expected.clone(), full, ex_s, ex_p)
        );
        assert_eq!(one_thread.4, super::tally::Tally::default());

        for idle in [1, 2, 3, 7, 64] {
            for splits_in_order in [0, 1, 2] {
                let schedule = Schedule {
                    splits_in_order,
                    idle,
                };
                let (got, used, got_s, got_p, tally) = run(usize::MAX, schedule);
                assert_eq!(
                    (got, used, got_s, got_p),
                    (expected.clone(), full, ex_s, ex_p)
                );
                assert!(
                    tally.batches > 1 && tally.committed > 0,
                    "schedule={schedule:?} tally={tally:?}"
                );
            }
        }

        let multi = Schedule {
            splits_in_order: 0,
            idle: 3,
        };
        for allowance in (0..full)
            .step_by((full / 16).max(1))
            .chain([full - 1, full])
        {
            let expected_row = run(allowance, IN_ORDER);
            let got_row = run(allowance, multi);
            assert_eq!(
                (got_row.0, got_row.1, got_row.2, got_row.3),
                (
                    expected_row.0,
                    expected_row.1,
                    expected_row.2,
                    expected_row.3
                ),
                "allowance={allowance}"
            );
        }
    }

    #[test]
    fn board_handles_late_worker_startup_across_batches() {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let index = ModelIndex::build(&ir);
        let (chart, piece) = unit_plane_segment();
        let memo = RwLock::default();
        let node = |eval: &Eval<'_, '_>, t: f64, _| {
            eval.charge(1)?;
            Ok([t * t + 1.0])
        };
        let job = Job {
            index: &index,
            chart: &chart,
            piece: &piece,
            node: &node,
            memo: &memo,
        };
        let board = Board::<1>::default();
        let gate = (Mutex::new(false), Condvar::new());

        let run_batch = |number: usize, nodes: Vec<f64>| {
            let ctx = service_context();
            let count = nodes.len();
            let mut batch = board.lock();
            batch.number = number;
            batch.origin = Some(Arc::new(Origin {
                checkpoint: ctx.checkpoint(),
                limit: 1 << 16,
                clears: 0,
            }));
            batch.nodes = nodes;
            batch.evaluated = std::iter::repeat_with(|| None).take(count).collect();
            batch.next = 0;
            batch.running = 0;
            batch.seats = 1;
            board.posted.notify_all();
            batch = board.drain(&job, batch);
            while batch.running > 0 {
                batch = board
                    .finished
                    .wait(batch)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            batch.seats = 0;
            batch.origin = None;
            let evaluated: Vec<Option<Evaluated<1>>> = std::mem::take(&mut batch.evaluated);
            let nodes = std::mem::take(&mut batch.nodes);
            drop(batch);
            for (t, item) in nodes.into_iter().zip(evaluated) {
                let item = item.expect("node evaluated");
                assert_eq!(item.value[0], t * t + 1.0);
            }
        };

        std::thread::scope(|scope| {
            let (board_ref, job_ref, gate_ref) = (&board, &job, &gate);
            scope.spawn(move || {
                let (lock, cv) = gate_ref;
                let mut ready = lock.lock().unwrap_or_else(PoisonError::into_inner);
                while !*ready {
                    ready = cv.wait(ready).unwrap_or_else(PoisonError::into_inner);
                }
                drop(ready);
                board_ref.work(job_ref);
            });

            // Batch 1 finishes completely before the worker starts `board.work`.
            run_batch(1, (0..16).map(|i| f64::from(i) * 0.05).collect());

            {
                let (lock, cv) = &gate;
                *lock.lock().unwrap_or_else(PoisonError::into_inner) = true;
                cv.notify_all();
            }

            // Batch 2 runs with the now-awake worker sharing the board.
            run_batch(2, (16..32).map(|i| f64::from(i) * 0.05).collect());
            board.close();
        });
        let batch: &Batch<1> = &board.lock();
        assert!(batch.closed);
    }
}
