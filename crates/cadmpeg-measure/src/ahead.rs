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
//! The nodes run on the process's worker pool. Its free permits are only a
//! snapshot: the pool may grant no helper, and then the calling thread
//! evaluates the whole batch. No batch starts while every thread already
//! measures an item of its own.
//!
//! [`ItemBudget::admits`]: crate::budget::ItemBudget::admits

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::RefCell;
use std::collections::HashSet;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError, RwLock};

use cadmpeg_core::decode::{DecodeArena, DecodeCheckpoint, DecodeTrace};
use cadmpeg_core::parallelism::{available_helpers, join_pool};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::index::ModelIndex;

use crate::boundary::piece::{Piece, Sample};
use crate::budget::{idle_threads, Memo, PassAllowance, Record};
use crate::canonical::surface::Chart;
use crate::context::Eval;
use crate::failure::Measure;
use crate::quadrature::{
    gauss_kronrod_nodes, integrate_point, Ahead, Integral, RuleSpec, Target, GK15,
};
use crate::{fast_map, FastMap};

const SPLITS_IN_ORDER: usize = 16;

const CANAL_SPLITS_IN_ORDER: usize = 1;

const NODES_PER_THREAD: usize = 4;

const RULE_ORDER: [usize; 15] = [7, 0, 14, 1, 13, 2, 12, 3, 11, 4, 10, 5, 9, 6, 8];

#[derive(Clone, Copy, Debug)]
pub(crate) struct Schedule {
    pub(crate) splits_in_order: usize,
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
            idle: available_helpers().min(idle_threads()),
        }
    }
}

pub(crate) type Node<'n, const N: usize> =
    dyn Fn(&Eval<'_, '_>, f64, Sample) -> Measure<[f64; N]> + Sync + 'n;

struct Evaluated<const N: usize> {
    value: [f64; N],
    record: Record,
    sample: Option<Sample>,
    trace: DecodeTrace,
}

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
    let mut reader = Reader {
        eval,
        job: &job,
        evaluated: &evaluated,
        tried: HashSet::default(),
        expensive_chart: matches!(chart, Chart::Canal(_) | Chart::Procedural(_)),
    };
    integrate_point(
        &mut charge,
        &mut at,
        Some(&mut reader),
        [piece.t0, piece.t1],
        breaks,
        &GK15,
        RuleSpec::gk15(target),
    )
}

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

struct Job<'j, 'ir, const N: usize> {
    index: &'j ModelIndex<'ir>,
    chart: &'j Chart<'j>,
    piece: &'j Piece<'j>,
    node: &'j Node<'j, N>,
    memo: &'j RwLock<Memo>,
}

struct Origin {
    checkpoint: DecodeCheckpoint,
    limit: usize,
    clears: usize,
}

impl<const N: usize> Job<'_, '_, N> {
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

struct Reader<'r, 'env, 'ctx, 'ir, 'm, const N: usize> {
    eval: &'r Eval<'ctx, 'ir>,
    job: &'env Job<'env, 'm, N>,
    evaluated: &'r RefCell<FastMap<u64, Evaluated<N>>>,
    tried: HashSet<u64, FastBuildHasher>,
    expensive_chart: bool,
}

impl<const N: usize> Ahead for Reader<'_, '_, '_, '_, '_, N> {
    fn panels(&mut self, splits: usize, a: f64, b: f64) -> Option<usize> {
        const PANEL_NODE_DIVISOR: usize = 2 * RULE_ORDER.len();
        let schedule = Schedule::now_for(self.expensive_chart);
        if splits < schedule.splits_in_order {
            return None;
        }
        let first = a.midpoint(a.midpoint(b));
        if self.tried.contains(&first.to_bits()) {
            return None;
        }
        let threads = schedule.idle.checked_add(1)?;
        let nodes = threads.checked_mul(NODES_PER_THREAD)?;
        if threads <= 1 {
            return None;
        }
        nodes
            .checked_sub(1_usize)?
            .checked_div(PANEL_NODE_DIVISOR)?
            .checked_add(1_usize)
    }

    fn evaluate(&mut self, panels: &[[f64; 2]]) {
        const PANEL_NODE_DIVISOR: usize = 2 * RULE_ORDER.len();
        let mut nodes = panels
            .len()
            .checked_mul(PANEL_NODE_DIVISOR)
            .map_or_else(Vec::new, Vec::with_capacity);
        for &[a, b] in panels {
            let middle = a.midpoint(b);
            if middle <= a || middle >= b {
                continue;
            }
            for [low, high] in [[a, middle], [middle, b]] {
                let at = gauss_kronrod_nodes(low, high);
                for index in RULE_ORDER {
                    let t = at[index];
                    if !self.tried.contains(&t.to_bits()) && !self.job.piece.keeps_sample(t) {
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
        self.tried.extend(nodes.iter().map(|t| t.to_bits()));
        let count = nodes.len();
        #[cfg(test)]
        let caller = std::thread::current().id();
        #[cfg(test)]
        let helper_nodes = AtomicUsize::new(0);
        let origin = Origin {
            checkpoint: self.eval.ctx.checkpoint(),
            limit: self.eval.work.remaining(),
            clears: self.eval.work.clears(),
        };
        let next = AtomicUsize::new(0);
        let results: Vec<Mutex<Option<Evaluated<N>>>> =
            (0..count).map(|_| Mutex::new(None)).collect();
        let job = self.job;
        let task = || loop {
            let position = next.fetch_add(1, Ordering::Relaxed);
            let Some(&t) = nodes.get(position) else {
                break;
            };
            #[cfg(test)]
            if std::thread::current().id() != caller {
                helper_nodes.fetch_add(1, Ordering::Relaxed);
            }
            let evaluated = std::panic::catch_unwind(AssertUnwindSafe(|| job.evaluate(&origin, t)))
                .ok()
                .flatten();
            *results[position]
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = evaluated;
        };
        join_pool(workers, &task, task);
        #[cfg(test)]
        {
            let on_helpers = helper_nodes.load(Ordering::Relaxed);
            tally::add(|tally| {
                tally.batches += 1;
                tally.evaluated += count;
                tally.helper_nodes += on_helpers;
                if on_helpers == 0 {
                    tally.caller_only_batches += 1;
                    tally.caller_only_nodes += count;
                }
            });
        }
        let mut evaluated = self.evaluated.borrow_mut();
        for (t, slot) in nodes.into_iter().zip(results) {
            if let Some(ahead) = slot.into_inner().unwrap_or_else(PoisonError::into_inner) {
                evaluated.insert(t.to_bits(), ahead);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tally {
    use std::cell::Cell;

    use super::Schedule;

    thread_local! {
        pub(crate) static FORCED: Cell<Option<Schedule>> = const { Cell::new(None) };
        pub(crate) static TALLY: Cell<Tally> = const { Cell::new(Tally::ZERO) };
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct Tally {
        pub(crate) batches: usize,
        pub(crate) evaluated: usize,
        pub(crate) committed: usize,
        pub(crate) helper_nodes: usize,
        pub(crate) caller_only_batches: usize,
        pub(crate) caller_only_nodes: usize,
    }

    impl Tally {
        const ZERO: Self = Self {
            batches: 0,
            evaluated: 0,
            committed: 0,
            helper_nodes: 0,
            caller_only_batches: 0,
            caller_only_nodes: 0,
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
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::math::{Point3, Vector3};

    use super::{integrate_piece, Schedule};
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

    fn plane_node(eval: &Eval<'_, '_>, t: f64) -> crate::failure::Measure<[f64; 2]> {
        eval.charge(7)?;
        Ok([(30.0 * t).sin(), (17.0 * t).cos()])
    }

    fn in_order_reference(
        index: &ModelIndex<'_>,
        chart: &Chart<'_>,
        piece: &Piece<'_>,
        target: Target<2>,
    ) -> (String, usize) {
        let ctx = service_context();
        let pass = PassAllowance::new(usize::MAX);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index,
            work: &slice,
        };
        let node = |eval: &Eval<'_, '_>, t: f64, _| plane_node(eval, t);
        let (integral, _) = scheduled(IN_ORDER, || {
            integrate_piece(&eval, chart, piece, &[], target, &node)
        });
        (format!("{integral:?}"), pass.used())
    }

    #[test]
    fn a_panicking_node_evaluated_ahead_falls_back_to_the_caller() {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let index = ModelIndex::build(&ir);
        let (chart, piece) = unit_plane_segment();
        let target = Target::outer([1.0, 1.0]);
        let (expected, expected_used) = in_order_reference(&index, &chart, &piece, target);

        let seen = AtomicUsize::new(0);
        let panicked = AtomicBool::new(false);
        // The first panel's 15 nodes run in order; the next node runs ahead.
        let node = |eval: &Eval<'_, '_>, t: f64, _| {
            let ahead = seen.fetch_add(1, Ordering::Relaxed) >= 15;
            assert!(
                !ahead || panicked.swap(true, Ordering::Relaxed),
                "a node evaluated ahead panics"
            );
            plane_node(eval, t)
        };
        let ctx = service_context();
        let pass = PassAllowance::new(usize::MAX);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice,
        };
        let (got, tally) = cadmpeg_core::parallelism::serially(|| {
            scheduled(
                Schedule {
                    splits_in_order: 0,
                    idle: 3,
                },
                || integrate_piece(&eval, &chart, &piece, &[], target, &node),
            )
        });
        assert_eq!(format!("{got:?}"), expected);
        assert_eq!(pass.used(), expected_used);
        assert!(panicked.load(Ordering::Relaxed));
        assert!(tally.batches > 0 && tally.committed > 0, "{tally:?}");
        assert_eq!(tally.helper_nodes, 0);
        assert_eq!(tally.caller_only_batches, tally.batches);
    }

    #[test]
    fn panels_refuses_an_idle_count_that_overflows() {
        use std::cell::RefCell;
        use std::collections::HashSet;
        use std::sync::RwLock;

        use super::{Job, Reader};
        use crate::quadrature::Ahead;

        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let index = ModelIndex::build(&ir);
        let (chart, piece) = unit_plane_segment();
        let memo = RwLock::default();
        let node = |eval: &Eval<'_, '_>, t: f64, _| plane_node(eval, t);
        let job = Job {
            index: &index,
            chart: &chart,
            piece: &piece,
            node: &node,
            memo: &memo,
        };
        let ctx = service_context();
        let pass = PassAllowance::new(1 << 16);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice,
        };
        let evaluated = RefCell::new(crate::fast_map());
        let mut reader = Reader {
            eval: &eval,
            job: &job,
            evaluated: &evaluated,
            tried: HashSet::default(),
            expensive_chart: true,
        };
        for idle in [usize::MAX, usize::MAX / 2] {
            let (panels, _) = scheduled(
                Schedule {
                    splits_in_order: 0,
                    idle,
                },
                || reader.panels(0, 0.0, 1.0),
            );
            assert_eq!(panels, None, "idle={idle}");
        }
    }

    #[test]
    #[ignore = "holds every permit of WorkerPool::global(); run with --ignored --test-threads=1"]
    fn a_batch_runs_on_the_caller_when_the_pool_grants_no_helper() {
        struct Release<'a>(&'a AtomicBool);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }

        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let index = ModelIndex::build(&ir);
        let (chart, piece) = unit_plane_segment();
        let target = Target::outer([1.0, 1.0]);
        let (expected, expected_used) = in_order_reference(&index, &chart, &piece, target);
        let node = |eval: &Eval<'_, '_>, t: f64, _| plane_node(eval, t);

        let release = AtomicBool::new(false);
        let hold = || {
            while !release.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
        };
        let (got, used, tally) =
            cadmpeg_core::parallelism::join_pool(cadmpeg_core::parallelism(), &hold, || {
                let _release = Release(&release);
                let ctx = service_context();
                let pass = PassAllowance::new(usize::MAX);
                let slice = pass.face_slice();
                let eval = Eval {
                    ctx: &ctx,
                    index: &index,
                    work: &slice,
                };
                let (integral, tally) = scheduled(
                    Schedule {
                        splits_in_order: 0,
                        idle: 3,
                    },
                    || integrate_piece(&eval, &chart, &piece, &[], target, &node),
                );
                (format!("{integral:?}"), pass.used(), tally)
            });
        assert_eq!(got, expected);
        assert_eq!(used, expected_used);
        assert!(tally.batches > 0 && tally.committed > 0, "{tally:?}");
        assert_eq!(tally.helper_nodes, 0);
        assert_eq!(tally.caller_only_batches, tally.batches);
        assert_eq!(tally.caller_only_nodes, tally.evaluated);
    }
}
