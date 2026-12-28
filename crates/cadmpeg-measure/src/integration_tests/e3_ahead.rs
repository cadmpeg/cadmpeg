// SPDX-License-Identifier: Apache-2.0
//! Preloaded Stage 1 / E3 benchmarks and parity tests for `ahead.rs`.
//!
//! Covers:
//! - `area::loop_integral` on canal and NURBS charts,
//! - `FluxFrame::loop_flux` parameterized across `ORIENTATION_COMPONENTS`,
//!   `SOLID_COMPONENTS`, `MEASURE_COMPONENTS`, and `exact_orientation` modes,
//! - a 32-face saturated-frontier tail fixture (31 cheap faces + 1 expensive
//!   speculative face) through `session::cut::measured_until_weighted`, and
//! - a 16-face sustained all-expensive negative-control fixture synchronized
//!   so all 16 faces hold live `ItemBudget` slices simultaneously.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis, WeightedPole3};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::NonZeroReal;

use crate::ahead::tally::{Tally, FORCED, TALLY};
use crate::area::loop_integral;
use crate::boundary::pcurve::Span;
use crate::boundary::piece::{CoedgeUse, Piece};
use crate::boundary::{LoopKind, ResolvedLoop};
use crate::budget::{ItemKind, PassAllowance};
use crate::cached_values::Placement;
use crate::canonical::surface::{Chart, NurbsChart, PlaneChart};
use crate::context::Eval;
use crate::flux::{FluxFrame, FLUX, MEASURE_COMPONENTS, ORIENTATION_COMPONENTS, SOLID_COMPONENTS};
use crate::integration_tests::procedural::{
    canal_quadrilateral, fillet_with_wavy_curve, last_curve_loop, only_canal,
};
use crate::owners::Owners;
use crate::report::UvSource;
use crate::session::cut::{Every, MeasureRun};
use crate::test_support::ahead::{scheduled, AHEAD, IN_ORDER, ONE_THREAD};
use crate::test_support::builders::service_context;

const BENCH_WARMUP: usize = 1;
const BENCH_ITERS: usize = 5;
const FRONTIER_FACE_LIMIT: usize = 1 << 24;
const TAIL_CHEAP_FACES: usize = 31;
const SATURATION_FACES: usize = 16;
const BARRIER_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy)]
enum LoopFixture {
    CanalQuad,
    CanalWavy,
    PolyNurbsWavy,
    RatNurbsWavy,
}

impl LoopFixture {
    fn build<'ir>(
        self,
        owners: &Owners<'_, 'ir>,
        canal: &Chart<'ir>,
        poly_chart: &Chart<'ir>,
        rat_chart: &Chart<'ir>,
        wavy_pcurve: &'ir PcurveGeometry,
    ) -> ResolvedLoop<'ir> {
        match self {
            Self::CanalQuad => canal_quadrilateral(),
            Self::CanalWavy => last_curve_loop(owners, canal),
            Self::PolyNurbsWavy => nurbs_pcurve_loop(owners, poly_chart, wavy_pcurve),
            Self::RatNurbsWavy => nurbs_pcurve_loop(owners, rat_chart, wavy_pcurve),
        }
    }
}

#[derive(Clone, Copy)]
enum MaskKind {
    Orientation,
    Solid,
    Measure,
}

impl MaskKind {
    const ALL: [Self; 3] = [Self::Orientation, Self::Solid, Self::Measure];

    const fn name(self) -> &'static str {
        match self {
            Self::Orientation => "orientation",
            Self::Solid => "solid",
            Self::Measure => "measure",
        }
    }

    const fn mask(self) -> [bool; FLUX] {
        match self {
            Self::Orientation => ORIENTATION_COMPONENTS,
            Self::Solid => SOLID_COMPONENTS,
            Self::Measure => MEASURE_COMPONENTS,
        }
    }
}

fn origin() -> Point3 {
    Point3::new(0.25, -0.5, 0.75)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RunOutcome {
    result: String,
    used: usize,
    slice_exhausted: bool,
    pass_exhausted: bool,
    tally: Tally,
}

fn add_tally(total: &mut Tally, other: Tally) {
    total.batches += other.batches;
    total.evaluated += other.evaluated;
    total.committed += other.committed;
    total.helper_nodes += other.helper_nodes;
    total.caller_only_batches += other.caller_only_batches;
    total.caller_only_nodes += other.caller_only_nodes;
}

struct RestoreTally {
    forced: Option<crate::ahead::Schedule>,
    tally: Tally,
}

impl Drop for RestoreTally {
    fn drop(&mut self) {
        FORCED.set(self.forced);
        TALLY.set(self.tally);
    }
}

fn run_production<T>(run: impl FnOnce() -> T) -> (T, Tally) {
    let _restore = RestoreTally {
        forced: FORCED.replace(None),
        tally: TALLY.replace(Tally::default()),
    };
    let value = run();
    (value, TALLY.take())
}

fn poly_nurbs_surface() -> NurbsSurface {
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let axis = || NurbsSurfaceAxis::new(3, knots.clone(), false);
    let rows = (0..4)
        .map(|i| {
            let u = f64::from(i) / 3.0;
            (0..4)
                .map(|j| {
                    let v = f64::from(j) / 3.0;
                    let z = 6.0 * (if (i + j) % 2 == 0 { 1.0 } else { -1.0 }) + 3.0 * u * v;
                    Point3::new(10.0 * u, 10.0 * v, z)
                })
                .collect()
        })
        .collect();
    NurbsSurface::new(axis(), axis(), NurbsPoleGrid::Polynomial { rows }, false).unwrap()
}

fn rational_nurbs_surface() -> NurbsSurface {
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let axis = || NurbsSurfaceAxis::new(3, knots.clone(), false);
    let rows = (0..4)
        .map(|i| {
            let u = f64::from(i) / 3.0;
            (0..4)
                .map(|j| {
                    let v = f64::from(j) / 3.0;
                    let z = 6.0 * (if (i + j) % 2 == 0 { 1.0 } else { -1.0 }) + 2.0 * (u - v);
                    let w = if (i == 1 && j == 1) || (i == 2 && j == 2) {
                        12.0
                    } else if (i + j) % 2 == 0 {
                        1.0
                    } else {
                        3.5
                    };
                    WeightedPole3 {
                        point: Point3::new(10.0 * u, 10.0 * v, z),
                        weight: NonZeroReal::new(w).unwrap(),
                    }
                })
                .collect()
        })
        .collect();
    NurbsSurface::new(axis(), axis(), NurbsPoleGrid::Rational { rows }, false).unwrap()
}

fn wavy_pcurve_geometry() -> PcurveGeometry {
    let degree = 6_u32;
    let pts: [(f64, f64); 7] = [
        (0.05, 0.10),
        (0.20, 0.95),
        (0.35, 0.10),
        (0.50, 0.95),
        (0.65, 0.10),
        (0.80, 0.95),
        (0.95, 0.10),
    ];
    let weights = vec![1.0, 800.0, 1.0, 400.0, 1.0, 1200.0, 1.0];
    let poles: Vec<Point2> = pts.iter().map(|&(u, v)| Point2::new(u, v)).collect();
    let count = poles.len();
    let mut knots = vec![0.0; count];
    knots.extend(std::iter::repeat_n(1.0, count));
    let nurbs = PcurveNurbs::new(
        degree,
        knots,
        PcurveNurbsPoles::from_lanes(poles, Some(weights)).unwrap(),
        false,
    )
    .unwrap();
    PcurveGeometry::Nurbs { nurbs }
}

fn nurbs_pcurve_loop<'ir>(
    owners: &Owners<'_, 'ir>,
    chart: &Chart<'ir>,
    geometry: &'ir PcurveGeometry,
) -> ResolvedLoop<'ir> {
    let use_ = CoedgeUse {
        coedge: &owners.ir.geometry.coedges[0],
        uv_source: UvSource::Pcurve,
        alpha: 0.0,
    };
    let wavy = Piece::pcurve(
        Span {
            geometry,
            t0: 0.0,
            t1: 1.0,
            fit: 0.0,
        },
        chart,
        use_,
        0.0,
    );
    let close = Piece::segment(
        [0.95, 0.10],
        [0.05, 0.10],
        Point3::new(0.0, 0.0, 0.0),
        false,
    );
    ResolvedLoop {
        kind: LoopKind::Ring,
        pieces: vec![wavy, close],
        net_shift: [0, 0],
        max_gap: 0.0,
        off_surface: 0.0,
        deviations: Vec::new(),
        directed: true,
        pcurve_order: Vec::new(),
    }
}

fn run_area_case(
    index: &ModelIndex<'_>,
    chart: &Chart<'_>,
    boundary: &ResolvedLoop<'_>,
    scale: f64,
    allowance: usize,
    schedule: Option<crate::ahead::Schedule>,
) -> RunOutcome {
    let ctx = service_context();
    let pass = PassAllowance::new(allowance);
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index,
        work: &slice,
    };
    let (res, tally) = match schedule {
        Some(sched) => scheduled(sched, || loop_integral(&eval, chart, boundary, 0.0, scale)),
        None => run_production(|| loop_integral(&eval, chart, boundary, 0.0, scale)),
    };
    RunOutcome {
        result: format!("{res:?}"),
        used: pass.used(),
        slice_exhausted: slice.exhausted(),
        pass_exhausted: pass.exhausted(),
        tally,
    }
}

fn run_flux_case(
    index: &ModelIndex<'_>,
    chart: &Chart<'_>,
    boundary: &ResolvedLoop<'_>,
    scale: f64,
    reach: f64,
    mask: MaskKind,
    exact_orientation: bool,
    allowance: usize,
    schedule: Option<crate::ahead::Schedule>,
) -> RunOutcome {
    let ctx = service_context();
    let pass = PassAllowance::new(allowance);
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index,
        work: &slice,
    };
    let frame = FluxFrame {
        chart,
        origin: origin(),
        scale,
        reach,
        active: mask.mask(),
        exact_orientation,
        span_bases: None,
    };
    let (res, tally) = match schedule {
        Some(sched) => scheduled(sched, || frame.loop_flux(&eval, boundary, 0.0, None)),
        None => run_production(|| frame.loop_flux(&eval, boundary, 0.0, None)),
    };
    RunOutcome {
        result: format!("{res:?}"),
        used: pass.used(),
        slice_exhausted: slice.exhausted(),
        pass_exhausted: pass.exhausted(),
        tally,
    }
}

fn assert_exhaustion_sweep(
    name: &str,
    full: usize,
    run: impl Fn(usize, crate::ahead::Schedule) -> RunOutcome,
) {
    let mut exhausted = 0_usize;
    let step = (full / 16).max(1);
    for allowance in (0..full)
        .step_by(step)
        .chain([full.saturating_sub(1), full])
    {
        let expected = run(allowance, IN_ORDER);
        let one = run(allowance, ONE_THREAD);
        assert_eq!(
            (
                one.result,
                one.used,
                one.slice_exhausted,
                one.pass_exhausted
            ),
            (
                expected.result.clone(),
                expected.used,
                expected.slice_exhausted,
                expected.pass_exhausted
            ),
            "{name} ONE_THREAD allowance={allowance}"
        );
        let got = run(allowance, AHEAD);
        assert_eq!(
            (
                got.result,
                got.used,
                got.slice_exhausted,
                got.pass_exhausted
            ),
            (
                expected.result,
                expected.used,
                expected.slice_exhausted,
                expected.pass_exhausted
            ),
            "{name} AHEAD allowance={allowance}"
        );
        exhausted += usize::from(expected.slice_exhausted);
    }
    assert!(exhausted > 0, "{name}: expected exhaustion hit in sweep");
}

struct Barrier {
    state: Mutex<(usize, usize)>,
    cv: Condvar,
    target: usize,
}

impl Barrier {
    fn new(target: usize) -> Self {
        Self {
            state: Mutex::new((0, 0)),
            cv: Condvar::new(),
            target,
        }
    }

    fn wait(&self, slot: usize) -> usize {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.0 += 1;
        guard.1 = guard.1.max(guard.0);
        if guard.0 >= self.target {
            self.cv.notify_all();
            return guard.1;
        }
        let deadline = Instant::now() + BARRIER_TIMEOUT;
        while guard.0 < self.target {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let (next, timed_out) = self
                .cv
                .wait_timeout(guard, remaining)
                .unwrap_or_else(PoisonError::into_inner);
            guard = next;
            if timed_out.timed_out() {
                break;
            }
        }
        let _ = slot;
        guard.1
    }
}

struct FrontierResult {
    results: Vec<(String, bool)>,
    used: usize,
    pass_exhausted: bool,
    total_ms: f64,
    tail_ms: f64,
    exp_ms: f64,
    peak_concurrent: usize,
    tally: Tally,
}

fn plane_chart() -> Chart<'static> {
    Chart::Plane(PlaneChart {
        origin: Point3::new(0.0, 0.0, 0.0),
        eu: Vector3::new(1.0, 0.0, 0.0),
        ev: Vector3::new(0.0, 1.0, 0.0),
        h: 1.0,
    })
}

fn run_tail_fixture<'ir>(
    owners: &Owners<'_, 'ir>,
    canal_chart: &Chart<'ir>,
    expensive_scale: f64,
    workers: usize,
    schedule: Option<crate::ahead::Schedule>,
) -> FrontierResult {
    let index = &owners.index;
    let cheap_chart = plane_chart();
    let total_faces = TAIL_CHEAP_FACES + 1;
    let items: Vec<(usize, bool)> = (0..total_faces).map(|i| (i, i == 0)).collect();
    let allowance = (total_faces + 1) * FRONTIER_FACE_LIMIT;
    let pass = PassAllowance::with_limits(allowance, FRONTIER_FACE_LIMIT, FRONTIER_FACE_LIMIT);
    let ctx = service_context();
    let cheap_done = AtomicUsize::new(0);
    let tail_start = Mutex::new(None::<Instant>);
    let exp_ms_bits = AtomicU64::new(0);
    let started = Instant::now();
    let measured = MeasureRun {
        ctx: &ctx,
        pass: &pass,
        kind: ItemKind::Face,
        workers,
    }
    .measure_until_weighted(
        &items,
        |&(_, expensive)| if expensive { 10_000 } else { 1 },
        |ctx, slice, &(_, expensive)| {
            let eval = Eval {
                ctx,
                index,
                work: slice,
            };
            let run = || {
                if expensive {
                    let t0 = Instant::now();
                    let boundary = last_curve_loop(owners, canal_chart);
                    let out = loop_integral(&eval, canal_chart, &boundary, 0.0, expensive_scale);
                    exp_ms_bits.store(t0.elapsed().as_secs_f64().to_bits(), Ordering::Relaxed);
                    out
                } else {
                    let boundary = canal_quadrilateral();
                    let out = loop_integral(&eval, &cheap_chart, &boundary, 0.0, 1.0);
                    if cheap_done.fetch_add(1, Ordering::AcqRel) + 1 == TAIL_CHEAP_FACES {
                        *tail_start.lock().unwrap_or_else(PoisonError::into_inner) =
                            Some(Instant::now());
                    }
                    out
                }
            };
            let (res, tally) = match schedule {
                Some(sched) => scheduled(sched, run),
                None => run_production(run),
            };
            Ok((format!("{res:?}"), tally))
        },
        Every,
    )
    .unwrap();
    let finished = Instant::now();
    let total_ms = finished.duration_since(started).as_secs_f64() * 1000.0;
    let tail_ms = tail_start
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .map_or(total_ms, |t| {
            finished.duration_since(t).as_secs_f64() * 1000.0
        });
    let exp_ms = f64::from_bits(exp_ms_bits.load(Ordering::Relaxed)) * 1000.0;
    let mut tally = Tally::default();
    let mut results = Vec::with_capacity(measured.len());
    for ((res, item_tally), slice_exhausted) in measured {
        add_tally(&mut tally, item_tally);
        results.push((res, slice_exhausted));
    }
    FrontierResult {
        results,
        used: pass.used(),
        pass_exhausted: pass.exhausted(),
        total_ms,
        tail_ms,
        exp_ms,
        peak_concurrent: 0,
        tally,
    }
}

fn run_saturation_fixture<'ir>(
    owners: &Owners<'_, 'ir>,
    canal_chart: &Chart<'ir>,
    expensive_scale: f64,
    workers: usize,
    schedule: Option<crate::ahead::Schedule>,
) -> FrontierResult {
    let index = &owners.index;
    let items: Vec<usize> = (0..SATURATION_FACES).collect();
    let allowance = (SATURATION_FACES + 1) * FRONTIER_FACE_LIMIT;
    let pass = PassAllowance::with_limits(allowance, FRONTIER_FACE_LIMIT, FRONTIER_FACE_LIMIT);
    let ctx = service_context();
    let barrier_target = workers.min(SATURATION_FACES).max(1);
    let start_barrier = Barrier::new(barrier_target);
    let end_barrier = Barrier::new(barrier_target);
    let started = Instant::now();
    let measured = MeasureRun {
        ctx: &ctx,
        pass: &pass,
        kind: ItemKind::Face,
        workers,
    }
    .measure_until_weighted(
        &items,
        |_| 100,
        |ctx, slice, &slot| {
            let boundary = last_curve_loop(owners, canal_chart);
            let peak = start_barrier.wait(slot);
            let eval = Eval {
                ctx,
                index,
                work: slice,
            };
            let (res, tally) = match schedule {
                Some(sched) => scheduled(sched, || {
                    loop_integral(&eval, canal_chart, &boundary, 0.0, expensive_scale)
                }),
                None => run_production(|| {
                    loop_integral(&eval, canal_chart, &boundary, 0.0, expensive_scale)
                }),
            };
            let _ = end_barrier.wait(slot);
            Ok((format!("{res:?}"), peak, tally))
        },
        Every,
    )
    .unwrap();
    let total_ms = started.elapsed().as_secs_f64() * 1000.0;
    let mut tally = Tally::default();
    let mut peak_concurrent = 0_usize;
    let mut results = Vec::with_capacity(measured.len());
    for ((res, peak, item_tally), slice_exhausted) in measured {
        add_tally(&mut tally, item_tally);
        peak_concurrent = peak_concurrent.max(peak);
        results.push((res, slice_exhausted));
    }
    FrontierResult {
        results,
        used: pass.used(),
        pass_exhausted: pass.exhausted(),
        total_ms,
        tail_ms: total_ms,
        exp_ms: total_ms,
        peak_concurrent,
        tally,
    }
}

fn median(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn print_bench_row(
    name: &str,
    mut times_ms: Vec<f64>,
    mut tail_ms: Vec<f64>,
    used: usize,
    tally: &Tally,
    extra: &str,
) {
    let med = median(&mut times_ms);
    let min = times_ms[0];
    let max = times_ms[times_ms.len() - 1];
    let tail_med = median(&mut tail_ms);
    println!(
        "{{\"case\":\"{name}\",\"median_ms\":{med:.3},\"min_ms\":{min:.3},\"max_ms\":{max:.3},\"tail_ms\":{tail_med:.3},\"used\":{used},\"batches\":{},\"evaluated\":{},\"committed\":{},\"helper_nodes\":{},\"caller_only_batches\":{},\"caller_only_nodes\":{}{extra}}}",
        tally.batches,
        tally.evaluated,
        tally.committed,
        tally.helper_nodes,
        tally.caller_only_batches,
        tally.caller_only_nodes,
    );
}

#[test]
fn e3_ahead_parity() {
    let ir = fillet_with_wavy_curve();
    let owners = Owners::new(&ir);
    let canal = Chart::Canal(Arc::new(only_canal(&owners)));
    let poly_surface = poly_nurbs_surface();
    let poly_chart = Chart::Nurbs(NurbsChart::new(&poly_surface, Placement::identity()).unwrap());
    let rat_surface = rational_nurbs_surface();
    let rat_chart = Chart::Nurbs(NurbsChart::new(&rat_surface, Placement::identity()).unwrap());
    let wavy_pcurve = wavy_pcurve_geometry();

    let area_cases = [
        ("area_canal_quad", &canal, LoopFixture::CanalQuad, 1.0),
        ("area_canal_wavy", &canal, LoopFixture::CanalWavy, 1.0),
        (
            "area_poly_nurbs",
            &poly_chart,
            LoopFixture::PolyNurbsWavy,
            0.25,
        ),
        (
            "area_rational_nurbs",
            &rat_chart,
            LoopFixture::RatNurbsWavy,
            0.25,
        ),
    ];

    for (name, chart, boundary, scale) in area_cases {
        let in_order = run_area_case(
            &owners.index,
            chart,
            &boundary.build(&owners, &canal, &poly_chart, &rat_chart, &wavy_pcurve),
            scale,
            usize::MAX,
            Some(IN_ORDER),
        );
        assert!(
            in_order.result.starts_with("Ok"),
            "{name}: {}",
            in_order.result
        );
        assert_eq!(in_order.tally, Tally::default(), "{name} IN_ORDER");

        let one = run_area_case(
            &owners.index,
            chart,
            &boundary.build(&owners, &canal, &poly_chart, &rat_chart, &wavy_pcurve),
            scale,
            usize::MAX,
            Some(ONE_THREAD),
        );
        assert_eq!(
            (
                one.result,
                one.used,
                one.slice_exhausted,
                one.pass_exhausted
            ),
            (
                in_order.result.clone(),
                in_order.used,
                in_order.slice_exhausted,
                in_order.pass_exhausted
            ),
            "{name} ONE_THREAD"
        );
        assert_eq!(one.tally, Tally::default(), "{name} ONE_THREAD");

        let ahead = run_area_case(
            &owners.index,
            chart,
            &boundary.build(&owners, &canal, &poly_chart, &rat_chart, &wavy_pcurve),
            scale,
            usize::MAX,
            Some(AHEAD),
        );
        assert_eq!(
            (
                ahead.result,
                ahead.used,
                ahead.slice_exhausted,
                ahead.pass_exhausted
            ),
            (
                in_order.result.clone(),
                in_order.used,
                in_order.slice_exhausted,
                in_order.pass_exhausted
            ),
            "{name} AHEAD"
        );
        assert!(
            ahead.tally.batches > 0 && ahead.tally.committed > 0,
            "{name}"
        );

        assert_exhaustion_sweep(name, in_order.used, |allowance, sched| {
            run_area_case(
                &owners.index,
                chart,
                &boundary.build(&owners, &canal, &poly_chart, &rat_chart, &wavy_pcurve),
                scale,
                allowance,
                Some(sched),
            )
        });
    }

    let flux_charts = [
        ("canal_quad", &canal, LoopFixture::CanalQuad, 1.0, 25.0),
        (
            "poly_nurbs",
            &poly_chart,
            LoopFixture::PolyNurbsWavy,
            0.25,
            15.0,
        ),
        (
            "rational_nurbs",
            &rat_chart,
            LoopFixture::RatNurbsWavy,
            0.25,
            15.0,
        ),
    ];

    for (chart_name, chart, boundary, scale, reach) in flux_charts {
        for mask in MaskKind::ALL {
            for exact_orientation in [false, true] {
                let name = format!(
                    "flux_{chart_name}_{}_exact_{exact_orientation}",
                    mask.name()
                );
                let in_order = run_flux_case(
                    &owners.index,
                    chart,
                    &boundary.build(&owners, &canal, &poly_chart, &rat_chart, &wavy_pcurve),
                    scale,
                    reach,
                    mask,
                    exact_orientation,
                    usize::MAX,
                    Some(IN_ORDER),
                );
                assert!(
                    in_order.result.starts_with("Ok"),
                    "{name}: {}",
                    in_order.result
                );
                let ahead = run_flux_case(
                    &owners.index,
                    chart,
                    &boundary.build(&owners, &canal, &poly_chart, &rat_chart, &wavy_pcurve),
                    scale,
                    reach,
                    mask,
                    exact_orientation,
                    usize::MAX,
                    Some(AHEAD),
                );
                assert_eq!(
                    (
                        ahead.result,
                        ahead.used,
                        ahead.slice_exhausted,
                        ahead.pass_exhausted
                    ),
                    (
                        in_order.result.clone(),
                        in_order.used,
                        in_order.slice_exhausted,
                        in_order.pass_exhausted
                    ),
                    "{name} AHEAD"
                );
                assert!(
                    ahead.tally.batches > 0 && ahead.tally.committed > 0,
                    "{name}"
                );

                assert_exhaustion_sweep(&name, in_order.used, |allowance, sched| {
                    run_flux_case(
                        &owners.index,
                        chart,
                        &boundary.build(&owners, &canal, &poly_chart, &rat_chart, &wavy_pcurve),
                        scale,
                        reach,
                        mask,
                        exact_orientation,
                        allowance,
                        Some(sched),
                    )
                });
            }
        }
    }

    let tail_in_order = run_tail_fixture(&owners, &canal, 0.1, 1, Some(IN_ORDER));
    let tail_ahead = run_tail_fixture(&owners, &canal, 0.1, 1, Some(AHEAD));
    assert_eq!(tail_ahead.results, tail_in_order.results, "tail results");
    assert_eq!(tail_ahead.used, tail_in_order.used, "tail used");
    assert_eq!(tail_ahead.pass_exhausted, tail_in_order.pass_exhausted);

    let sat_in_order = run_saturation_fixture(&owners, &canal, 1.0, 1, Some(IN_ORDER));
    let sat_ahead = run_saturation_fixture(&owners, &canal, 1.0, 1, Some(AHEAD));
    assert_eq!(sat_ahead.results, sat_in_order.results, "sat results");
    assert_eq!(sat_ahead.used, sat_in_order.used, "sat used");
    assert_eq!(sat_ahead.pass_exhausted, sat_in_order.pass_exhausted);
}

#[test]
#[ignore = "uses WorkerPool::global(); run with --release --ignored --nocapture --test-threads=1"]
fn e3_ahead_global_participation() {
    let ir = fillet_with_wavy_curve();
    let owners = Owners::new(&ir);
    let canal = Chart::Canal(Arc::new(only_canal(&owners)));
    let poly_surface = poly_nurbs_surface();
    let poly_chart = Chart::Nurbs(NurbsChart::new(&poly_surface, Placement::identity()).unwrap());
    let rat_surface = rational_nurbs_surface();
    let rat_chart = Chart::Nurbs(NurbsChart::new(&rat_surface, Placement::identity()).unwrap());
    let wavy_pcurve = wavy_pcurve_geometry();
    let workers = cadmpeg_core::parallelism();
    let mut failures = Vec::<String>::new();

    let area_cases = [
        ("area_canal_quad", &canal, LoopFixture::CanalQuad, 1.0),
        ("area_canal_wavy", &canal, LoopFixture::CanalWavy, 1.0),
        (
            "area_poly_nurbs",
            &poly_chart,
            LoopFixture::PolyNurbsWavy,
            0.25,
        ),
        (
            "area_rational_nurbs",
            &rat_chart,
            LoopFixture::RatNurbsWavy,
            0.25,
        ),
    ];

    for (name, chart, boundary, scale) in area_cases {
        let in_order = run_area_case(
            &owners.index,
            chart,
            &boundary.build(&owners, &canal, &poly_chart, &rat_chart, &wavy_pcurve),
            scale,
            usize::MAX,
            Some(IN_ORDER),
        );
        let prod = run_area_case(
            &owners.index,
            chart,
            &boundary.build(&owners, &canal, &poly_chart, &rat_chart, &wavy_pcurve),
            scale,
            usize::MAX,
            None,
        );
        assert_eq!(
            (
                prod.result,
                prod.used,
                prod.slice_exhausted,
                prod.pass_exhausted
            ),
            (
                in_order.result,
                in_order.used,
                in_order.slice_exhausted,
                in_order.pass_exhausted
            ),
            "{name} PROD"
        );
        println!("e3_case {name}: used={} tally={:?}", prod.used, prod.tally);
        if workers > 1
            && !(prod.tally.batches > 0 && prod.tally.committed > 0 && prod.tally.helper_nodes > 0)
        {
            failures.push(format!(
                "{name}: missing helper participation: {:?}",
                prod.tally
            ));
        }
    }

    let flux_charts = [
        ("canal_quad", &canal, LoopFixture::CanalQuad, 1.0, 25.0),
        (
            "poly_nurbs",
            &poly_chart,
            LoopFixture::PolyNurbsWavy,
            0.25,
            15.0,
        ),
        (
            "rational_nurbs",
            &rat_chart,
            LoopFixture::RatNurbsWavy,
            0.25,
            15.0,
        ),
    ];

    for (chart_name, chart, boundary, scale, reach) in flux_charts {
        for mask in MaskKind::ALL {
            for exact_orientation in [false, true] {
                let name = format!(
                    "flux_{chart_name}_{}_exact_{exact_orientation}",
                    mask.name()
                );
                let in_order = run_flux_case(
                    &owners.index,
                    chart,
                    &boundary.build(&owners, &canal, &poly_chart, &rat_chart, &wavy_pcurve),
                    scale,
                    reach,
                    mask,
                    exact_orientation,
                    usize::MAX,
                    Some(IN_ORDER),
                );
                let prod = run_flux_case(
                    &owners.index,
                    chart,
                    &boundary.build(&owners, &canal, &poly_chart, &rat_chart, &wavy_pcurve),
                    scale,
                    reach,
                    mask,
                    exact_orientation,
                    usize::MAX,
                    None,
                );
                assert_eq!(
                    (
                        prod.result,
                        prod.used,
                        prod.slice_exhausted,
                        prod.pass_exhausted
                    ),
                    (
                        in_order.result,
                        in_order.used,
                        in_order.slice_exhausted,
                        in_order.pass_exhausted
                    ),
                    "{name} PROD"
                );
                println!("e3_case {name}: used={} tally={:?}", prod.used, prod.tally);
                if workers > 1
                    && !(prod.tally.batches > 0
                        && prod.tally.committed > 0
                        && prod.tally.helper_nodes > 0)
                {
                    failures.push(format!(
                        "{name}: missing helper participation: {:?}",
                        prod.tally
                    ));
                }
            }
        }
    }

    let tail_in_order = run_tail_fixture(&owners, &canal, 0.1, 1, Some(IN_ORDER));
    let tail_prod = run_tail_fixture(&owners, &canal, 0.1, workers, None);
    assert_eq!(tail_prod.results, tail_in_order.results, "tail results");
    assert_eq!(tail_prod.used, tail_in_order.used, "tail used");
    assert_eq!(tail_prod.pass_exhausted, tail_in_order.pass_exhausted);
    println!(
        "e3_case tail: used={} total_ms={:.3} tail_ms={:.3} exp_ms={:.3} tally={:?}",
        tail_prod.used, tail_prod.total_ms, tail_prod.tail_ms, tail_prod.exp_ms, tail_prod.tally
    );
    if workers > 1
        && !(tail_prod.tally.batches > 0
            && tail_prod.tally.committed > 0
            && tail_prod.tally.helper_nodes > 0)
    {
        failures.push(format!(
            "tail: missing helper participation: {:?}",
            tail_prod.tally
        ));
    }

    let sat_in_order = run_saturation_fixture(&owners, &canal, 1.0, 1, Some(IN_ORDER));
    let sat_prod = run_saturation_fixture(&owners, &canal, 1.0, workers, None);
    assert_eq!(sat_prod.results, sat_in_order.results, "saturation results");
    assert_eq!(sat_prod.used, sat_in_order.used, "saturation used");
    assert_eq!(sat_prod.pass_exhausted, sat_in_order.pass_exhausted);
    println!(
        "e3_case sat: used={} peak={} total_ms={:.3} tally={:?}",
        sat_prod.used, sat_prod.peak_concurrent, sat_prod.total_ms, sat_prod.tally
    );
    if workers >= SATURATION_FACES {
        assert_eq!(
            sat_prod.peak_concurrent, SATURATION_FACES,
            "saturation did not reach full {SATURATION_FACES}-face overlap"
        );
        assert_eq!(
            sat_prod.tally,
            Tally::default(),
            "expected zero speculation during {SATURATION_FACES}-face saturation"
        );
    }
    assert!(failures.is_empty(), "failures:\n{}", failures.join("\n"));
}

#[test]
#[ignore = "E3 quiet-host benchmark; run with --release --ignored --nocapture --test-threads=1"]
fn e3_ahead_bench() {
    let ir = fillet_with_wavy_curve();
    let owners = Owners::new(&ir);
    let canal = Chart::Canal(Arc::new(only_canal(&owners)));
    let poly_surface = poly_nurbs_surface();
    let poly_chart = Chart::Nurbs(NurbsChart::new(&poly_surface, Placement::identity()).unwrap());
    let rat_surface = rational_nurbs_surface();
    let rat_chart = Chart::Nurbs(NurbsChart::new(&rat_surface, Placement::identity()).unwrap());
    let wavy_pcurve = wavy_pcurve_geometry();
    let workers = cadmpeg_core::parallelism();
    println!("{{\"meta\":{{\"variant\":\"option_b_pool_schedule\",\"workers\":{workers},\"warmup\":{BENCH_WARMUP},\"iters\":{BENCH_ITERS}}}}}");

    let area_cases = [
        ("area_canal_quad", &canal, LoopFixture::CanalQuad, 1.0),
        ("area_canal_wavy", &canal, LoopFixture::CanalWavy, 1.0),
        (
            "area_poly_nurbs",
            &poly_chart,
            LoopFixture::PolyNurbsWavy,
            0.25,
        ),
        (
            "area_rational_nurbs",
            &rat_chart,
            LoopFixture::RatNurbsWavy,
            0.25,
        ),
    ];

    for (name, chart, boundary, scale) in area_cases {
        for _ in 0..BENCH_WARMUP {
            let _ = run_area_case(
                &owners.index,
                chart,
                &boundary.build(&owners, &canal, &poly_chart, &rat_chart, &wavy_pcurve),
                scale,
                usize::MAX,
                None,
            );
        }
        let mut times = Vec::with_capacity(BENCH_ITERS);
        let mut used = 0;
        let mut tally = Tally::default();
        for _ in 0..BENCH_ITERS {
            let b = boundary.build(&owners, &canal, &poly_chart, &rat_chart, &wavy_pcurve);
            let t0 = Instant::now();
            let out = run_area_case(&owners.index, chart, &b, scale, usize::MAX, None);
            times.push(t0.elapsed().as_secs_f64() * 1000.0);
            used = out.used;
            tally = out.tally;
        }
        print_bench_row(name, times.clone(), times, used, &tally, "");
    }

    let flux_charts = [
        ("canal_quad", &canal, LoopFixture::CanalQuad, 1.0, 25.0),
        (
            "poly_nurbs",
            &poly_chart,
            LoopFixture::PolyNurbsWavy,
            0.25,
            15.0,
        ),
        (
            "rational_nurbs",
            &rat_chart,
            LoopFixture::RatNurbsWavy,
            0.25,
            15.0,
        ),
    ];

    for (chart_name, chart, boundary, scale, reach) in flux_charts {
        for mask in MaskKind::ALL {
            for exact_orientation in [false, true] {
                let name = format!(
                    "flux_{chart_name}_{}_exact_{exact_orientation}",
                    mask.name()
                );
                for _ in 0..BENCH_WARMUP {
                    let _ = run_flux_case(
                        &owners.index,
                        chart,
                        &boundary.build(&owners, &canal, &poly_chart, &rat_chart, &wavy_pcurve),
                        scale,
                        reach,
                        mask,
                        exact_orientation,
                        usize::MAX,
                        None,
                    );
                }
                let mut times = Vec::with_capacity(BENCH_ITERS);
                let mut used = 0;
                let mut tally = Tally::default();
                for _ in 0..BENCH_ITERS {
                    let b = boundary.build(&owners, &canal, &poly_chart, &rat_chart, &wavy_pcurve);
                    let t0 = Instant::now();
                    let out = run_flux_case(
                        &owners.index,
                        chart,
                        &b,
                        scale,
                        reach,
                        mask,
                        exact_orientation,
                        usize::MAX,
                        None,
                    );
                    times.push(t0.elapsed().as_secs_f64() * 1000.0);
                    used = out.used;
                    tally = out.tally;
                }
                print_bench_row(&name, times.clone(), times, used, &tally, "");
            }
        }
    }

    for _ in 0..BENCH_WARMUP {
        let _ = run_tail_fixture(&owners, &canal, 0.1, workers, None);
    }
    let mut times = Vec::with_capacity(BENCH_ITERS);
    let mut tails = Vec::with_capacity(BENCH_ITERS);
    let mut exps = Vec::with_capacity(BENCH_ITERS);
    let mut used = 0;
    let mut tally = Tally::default();
    for _ in 0..BENCH_ITERS {
        let out = run_tail_fixture(&owners, &canal, 0.1, workers, None);
        times.push(out.total_ms);
        tails.push(out.tail_ms);
        exps.push(out.exp_ms);
        used = out.used;
        tally = out.tally;
    }
    let exp_med = median(&mut exps);
    print_bench_row(
        "frontier_tail_31cheap_1exp",
        times,
        tails,
        used,
        &tally,
        &format!(",\"exp_ms\":{exp_med:.3}"),
    );

    for _ in 0..BENCH_WARMUP {
        let _ = run_saturation_fixture(&owners, &canal, 1.0, workers, None);
    }
    let mut times = Vec::with_capacity(BENCH_ITERS);
    let mut tails = Vec::with_capacity(BENCH_ITERS);
    let mut used = 0;
    let mut tally = Tally::default();
    let mut peak = 0;
    for _ in 0..BENCH_ITERS {
        let out = run_saturation_fixture(&owners, &canal, 1.0, workers, None);
        times.push(out.total_ms);
        tails.push(out.tail_ms);
        used = out.used;
        tally = out.tally;
        peak = out.peak_concurrent;
    }
    print_bench_row(
        "frontier_negctrl_16exp",
        times,
        tails,
        used,
        &tally,
        &format!(",\"peak_concurrent\":{peak}"),
    );
}
