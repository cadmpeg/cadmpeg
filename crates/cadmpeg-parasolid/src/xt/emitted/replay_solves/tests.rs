// SPDX-License-Identifier: Apache-2.0

use std::cell::Cell;

use cadmpeg_core::decode::{DecodeArena, DecodeDepth, DecodePolicy, ResourceLimits};
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::NurbsPoleGrid;
use cadmpeg_ir::math::Vector3;

use super::*;
use cadmpeg_ir::geometry::SurfaceGeometry;

mod repeated_solves;

fn plane() -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    )
}

fn line() -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 1.0, 1.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    ))
}

#[test]
fn a_signed_zero_in_a_spine_knot_changes_the_fit_key() {
    let spine = |start: f64| {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::new(
                1,
                vec![start, 0.0, 1.0, 1.0],
                NurbsPoles3::Polynomial {
                    points: vec![Point3::new(0.0, 1.0, 1.0), Point3::new(1.0, 1.0, 1.0)],
                },
                false,
            )
            .unwrap(),
        ))
    };
    let floor = plane();
    let key = |curve: &CurveGeometry| {
        InputKey::new(&BlendInputs {
            spine: curve,
            supports: [&floor, &floor],
            radius: 1.0,
            boundary: &[],
            vertices: &[],
            tolerance: 0.01,
        })
        .unwrap()
    };
    assert!(key(&spine(0.0)) == key(&spine(0.0)));
    assert!(key(&spine(0.0)) != key(&spine(-0.0)));
}

#[test]
fn procedural_carriers_do_not_share_solved_carrier_keys() {
    let CurveGeometry::Solved(curve) = line() else {
        unreachable!()
    };
    let procedural = CurveGeometry::Procedural {
        construction: cadmpeg_ir::ids::ProceduralCurveId::mint("test:model:curve#construction")
            .unwrap(),
        cache: Some(curve),
    };
    assert!(InputKey::default().curve(&procedural).is_none());
    let procedural = SurfaceGeometry::Procedural {
        construction: cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:model:surface#construction")
            .unwrap(),
        cache: Some(plane()),
    };
    assert!(InputKey::default().surface_geometry(&procedural).is_none());
}

#[test]
fn a_reused_fit_replays_admission_and_reruns_at_the_original_refusal() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_entities: 2,
            ..ResourceLimits::default()
        },
    };
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let budget = Budget::default();
    let memo = RwLock::new(Memo::default());
    let calls = Cell::new(0);
    let solve = || {
        budget.solve(
            &ctx,
            &[&memo],
            &memo,
            Some(InputKey::default()),
            || {
                calls.set(calls.get() + 1);
                ctx.charge_entities(1, "geometric operation")?;
                Ok(7)
            },
            |_| Some(0),
        )
    };
    assert_eq!(solve().unwrap(), 7);
    assert_eq!(solve().unwrap(), 7);
    assert_eq!(calls.get(), 1);
    let CodecError::ResourceLimit(limit) = solve().unwrap_err() else {
        panic!("expected the original resource refusal");
    };
    assert_eq!(limit.operation, "geometric operation");
    assert_eq!(calls.get(), 2);
}

#[test]
fn a_full_budget_evicts_the_entries_of_the_least_recent_state() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let replay = ReplaySolves::default();
    let calls = Cell::new(0);
    let solve = |word: u64| {
        let mut key = InputKey::default();
        key.add([word].into_iter()).unwrap();
        replay.fit(
            &ctx,
            &replay.shared.sections,
            Some(key),
            || {
                calls.set(calls.get() + 1);
                Ok(None)
            },
            |_| Some(0),
        )
    };
    let full = u64::try_from(CACHE_ENTRIES).unwrap();
    for word in 0..full {
        solve(word).unwrap();
    }
    replay.next_state();
    solve(0).unwrap();
    solve(full).unwrap();
    let solved = calls.get();
    solve(0).unwrap();
    solve(full).unwrap();
    assert_eq!(calls.get(), solved);
    solve(1).unwrap();
    assert_eq!(calls.get(), solved + 1);
}

#[test]
fn a_budget_full_of_its_own_state_admits_what_fits_and_evicts_in_the_next_state() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let replay = ReplaySolves::default();
    let calls = Cell::new(0);
    let solve = |word: u64, bytes: u64| {
        let mut key = InputKey::default();
        key.add([word].into_iter()).unwrap();
        replay.fit(
            &ctx,
            &replay.shared.sections,
            Some(key),
            || {
                calls.set(calls.get() + 1);
                Ok(None)
            },
            |_| Some(bytes),
        )
    };
    let large = CACHE_BYTES / 16 * 5;
    for word in 0..3 {
        solve(word, large).unwrap();
    }
    solve(3, CACHE_BYTES / 8).unwrap();
    solve(4, 1024).unwrap();
    let solved = calls.get();
    solve(4, 1024).unwrap();
    assert_eq!(calls.get(), solved);
    solve(3, CACHE_BYTES / 8).unwrap();
    assert_eq!(calls.get(), solved + 1);
    replay.next_state();
    solve(3, CACHE_BYTES / 8).unwrap();
    solve(3, CACHE_BYTES / 8).unwrap();
    assert_eq!(calls.get(), solved + 2);
}

#[test]
fn a_memoized_key_is_charged_for_its_words_only() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let budget = Budget::default();
    let memo = RwLock::new(Memo::default());
    let mut key = InputKey(Vec::with_capacity(64));
    key.add([1, 2, 3].into_iter()).unwrap();
    budget
        .solve(
            &ctx,
            &[&memo],
            &memo,
            Some(key),
            || Ok::<_, CodecError>(()),
            |()| Some(0),
        )
        .unwrap();
    assert_eq!(lock(&budget.held).bytes, 3 * 8);
}

#[test]
fn a_reused_cover_check_answers_for_its_own_allowance() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let axis =
        || cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 10.0, 10.0], false);
    let corner = |x, y| Point3::new(x, y, 0.0);
    let surface = NurbsSurface::new(
        axis(),
        axis(),
        NurbsPoleGrid::Polynomial {
            rows: vec![
                vec![corner(0.0, 0.0), corner(0.0, 10.0)],
                vec![corner(10.0, 0.0), corner(10.0, 10.0)],
            ],
        },
        false,
    )
    .unwrap();
    let cache = BlendCache {
        surface,
        fit_tolerance: 0.0,
    };
    let spine = line();
    let points = [Point3::new(2.0, 5.0, 0.5), Point3::new(8.0, 5.0, 0.5)];
    let replay = ReplaySolves::default();
    let covers = |allowed| {
        ReplaySolves::covers(Some(&replay), &ctx, &cache, &spine, &points, allowed).unwrap()
    };
    assert_eq!(covers(1.0), Some(true));
    assert_eq!(covers(0.1), Some(false));
    assert_eq!(covers(1.0), Some(true));
    assert_eq!(covers(0.1), Some(false));
}

#[test]
fn a_reused_surface_curve_fit_answers_for_its_own_range() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let surface = SurfaceGeometry::Solved(plane());
    let support = carrier::Support::Surface(&surface);
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)],
            None,
            false,
        )
        .unwrap(),
    };
    let breaks = [0.0, 0.0, 1.0, 1.0];
    let replay = ReplaySolves::default();
    let fit = |solves, range| {
        ReplaySolves::fit_surface_curve(solves, &ctx, support, &pcurve, range, &breaks)
            .unwrap()
            .unwrap()
    };
    let whole = fit(Some(&replay), [0.0, 1.0]);
    let half = fit(Some(&replay), [0.0, 0.5]);
    assert_ne!(whole, half);
    assert_eq!(fit(Some(&replay), [0.0, 1.0]), whole);
    assert_eq!(fit(Some(&replay), [0.0, 0.5]), half);
    assert_eq!(fit(None, [0.0, 0.5]), half);
}

#[test]
fn a_section_fit_over_a_fitted_stretch_reuses_that_fit() {
    let floor = plane();
    let wall = SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    );
    let spine = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 2.0, 2.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    ));
    let whole = [
        Point3::new(0.0, 2.0, 0.0),
        Point3::new(10.0, 2.0, 0.0),
        Point3::new(0.0, 0.0, 2.0),
        Point3::new(10.0, 0.0, 2.0),
    ];
    // A later feature splits the face's edge on the floor: its boundary
    // changes and still spans the same stretch of spine.
    let split = [
        whole[0],
        Point3::new(5.0, 2.0, 0.0),
        whole[1],
        whole[2],
        whole[3],
    ];
    let inputs = |boundary| BlendInputs {
        spine: &spine,
        supports: [&floor, &wall],
        radius: 2.0,
        boundary,
        vertices: boundary,
        tolerance: 1.0e-6,
    };
    let arena = DecodeArena::new();
    let fresh = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    ReplaySolves::fit_sections(None, &fresh, &inputs(&whole)).unwrap();
    let expected = ReplaySolves::fit_sections(None, &fresh, &inputs(&split))
        .unwrap()
        .expect("a quarter cylinder");

    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let replay = ReplaySolves::default();
    ReplaySolves::fit_sections(Some(&replay), &ctx, &inputs(&whole)).unwrap();
    replay.next_state();
    let reused = ReplaySolves::fit_sections(Some(&replay), &ctx, &inputs(&split))
        .unwrap()
        .expect("a quarter cylinder");
    assert_eq!(read_lock(&replay.shared.sections).entries.len(), 2);
    assert_eq!(read_lock(&replay.shared.stretches).entries.len(), 1);
    assert_eq!(reused.cache.surface, expected.cache.surface);
    assert_eq!(
        reused.cache.fit_tolerance.to_bits(),
        expected.cache.fit_tolerance.to_bits()
    );
    assert_eq!(reused.holds, expected.holds);
    assert_eq!(
        format!("{:?}", ctx.checkpoint()),
        format!("{:?}", fresh.checkpoint())
    );
}

#[test]
fn a_solve_another_thread_runs_is_waited_for_and_not_run_again() {
    let budget = Budget::default();
    let memo = RwLock::new(Memo::default());
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let (started, running) = std::sync::mpsc::channel();
    let (finish, finishing) = std::sync::mpsc::channel::<()>();
    let solve = |hold: Option<(&std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>| {
        let arena = DecodeArena::new();
        let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        budget
            .solve(
                &ctx,
                &[&memo],
                &memo,
                Some(InputKey(vec![1])),
                || {
                    calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if let Some((started, finishing)) = hold {
                        started.send(()).unwrap();
                        finishing.recv().unwrap();
                    }
                    Ok::<_, CodecError>(7)
                },
                |_| Some(0),
            )
            .unwrap()
    };
    let results = std::thread::scope(|scope| {
        let first = scope.spawn(|| solve(Some((&started, finishing))));
        running.recv().unwrap();
        let second = scope.spawn(|| solve(None));
        while read_lock(&memo)
            .running
            .values()
            .all(|flight| Arc::strong_count(flight) < 3)
        {
            std::thread::yield_now();
        }
        finish.send(()).unwrap();
        [first.join().unwrap(), second.join().unwrap()]
    });
    assert_eq!(results, [7, 7]);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn replay_keys_follow_the_mark_even_when_workers_finish_out_of_order() {
    let mut baseline = StateBaseline::default();
    baseline.marks.extend([(30, 0), (20, 1), (10, 2)]);
    baseline.changes.insert(7, vec![1]);
    let baseline = Arc::new(baseline);
    let solves = ReplaySolves::default();
    let face_key = |mark, id| {
        let at = solves.at_mark(&baseline, mark);
        let mut key = InputKey::default();
        at.version()?.stamp(&mut key, id)?;
        Some(key)
    };
    let face = "test:model:face#7";
    assert!(face_key(10, face) != face_key(30, face));
    assert!(face_key(20, face) == face_key(10, face));
    let clean = "test:model:face#8";
    assert!(face_key(10, clean) == face_key(30, clean));
    assert!(face_key(40, clean).is_none());
    assert!(face_key(10, "test:model:face#synthetic").is_none());
}

#[test]
fn rail_order_hits_repeat_the_charge_and_changes_force_a_new_read() {
    let mut baseline = StateBaseline::default();
    baseline.marks.extend([(30, 0), (20, 1), (10, 2)]);
    baseline.changes.insert(7, vec![1]);
    let baseline = Arc::new(baseline);
    let solves = ReplaySolves::default();
    let arena = DecodeArena::new();
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_entities: 3,
            ..ResourceLimits::default()
        },
    };
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let calls = Cell::new(0);
    let read = |mark| {
        let at = solves.at_mark(&baseline, mark);
        let mut key = InputKey::default();
        at.version()
            .unwrap()
            .stamp(&mut key, "test:model:blend#7")
            .unwrap();
        at.rail_order(&ctx, Some(key), || {
            calls.set(calls.get() + 1);
            ctx.admit_optional(0, 1, "rail order")?;
            Ok(Some(usize::from(mark == 30)))
        })
    };
    assert_eq!(read(20).unwrap(), Some(0));
    assert_eq!(read(30).unwrap(), Some(1));
    assert_eq!(read(10).unwrap(), Some(0));
    assert_eq!(calls.get(), 2);
    assert_eq!(read(10).unwrap_err().operation, "rail order");
    assert_eq!(calls.get(), 3);
}
