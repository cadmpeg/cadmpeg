// SPDX-License-Identifier: Apache-2.0

use std::cell::Cell;

use cadmpeg_core::decode::{DecodeArena, DecodeDepth, DecodePolicy, ResourceLimits};
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::NurbsPoleGrid;
use cadmpeg_ir::math::{Point2, Vector3};

use super::*;
use cadmpeg_ir::geometry::SurfaceGeometry;

mod repeated_solves;

fn plane() -> SolvedSurfaceGeometry {
    cadmpeg_test_support::model::xy_plane()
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
            spine: &ProjectedSpine::new(curve),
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
        panic!("unexpected branch")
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

fn fit_word(
    ctx: &DecodeContext<'_>,
    replay: &ReplaySolves,
    calls: &Cell<usize>,
    word: u64,
    bytes: u64,
) -> Result<(), CodecError> {
    let mut key = CompactInputKey::default();
    key.add([word].into_iter()).unwrap();
    replay
        .fit(
            ctx,
            &replay.shared.sections,
            Some(key),
            || {
                calls.set(calls.get() + 1);
                Ok(None)
            },
            |_| Some(bytes),
        )
        .map(drop)
}

#[test]
fn a_retired_spine_generation_is_evicted_and_a_later_insert_caches() {
    use crate::xt::emitted::blend_fit::SOLVED_SPINE_BYTES;

    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let replay = ReplaySolves::default();
    let calls = Cell::new(0);
    let bytes = SOLVED_SPINE_BYTES / 3;
    replay.next_state();
    for word in 0..2 {
        replay
            .shared
            .spines
            .remember(&ctx, word, bytes, &calls)
            .unwrap();
    }
    let filled = calls.get();
    replay.next_state();
    replay
        .shared
        .spines
        .remember(&ctx, 2, bytes, &calls)
        .unwrap();
    replay
        .shared
        .spines
        .remember(&ctx, 2, bytes, &calls)
        .unwrap();
    assert_eq!(calls.get(), filled + 1);
}

#[test]
fn a_full_budget_evicts_the_entries_of_the_least_recent_state() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let replay = ReplaySolves::default();
    let calls = Cell::new(0);
    let solve = |word| fit_word(&ctx, &replay, &calls, word, 0);
    let full = u64::try_from(GEOMETRY_CACHE_ENTRIES).unwrap();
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
    let solve = |word, bytes| fit_word(&ctx, &replay, &calls, word, bytes);
    let large = FIT_CACHE_BYTES / 16 * 5;
    for word in 0..3 {
        solve(word, large).unwrap();
    }
    solve(3, FIT_CACHE_BYTES / 8).unwrap();
    solve(4, 1024).unwrap();
    let solved = calls.get();
    solve(4, 1024).unwrap();
    assert_eq!(calls.get(), solved);
    solve(3, FIT_CACHE_BYTES / 8).unwrap();
    assert_eq!(calls.get(), solved + 1);
    replay.next_state();
    solve(3, FIT_CACHE_BYTES / 8).unwrap();
    solve(3, FIT_CACHE_BYTES / 8).unwrap();
    assert_eq!(calls.get(), solved + 2);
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
    let spine = ProjectedSpine::new(&spine);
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
    let split = [
        whole[0],
        Point3::new(5.0, 2.0, 0.0),
        whole[1],
        whole[2],
        whole[3],
    ];
    let spine = ProjectedSpine::new(&spine);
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
        while !read_lock(&memo).running.has_waiter() {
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
fn support_deviation_and_endpoint_memo_invalidation() {
    use cadmpeg_ir::geometry::pcurve::LinePcurve;
    use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
    use cadmpeg_ir::index::{ModelIndex, StandardIndex};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::PositiveLength;

    let mut baseline = StateBaseline::default();
    baseline.marks.extend([(30, 0), (20, 1)]);
    let baseline = Arc::new(baseline);
    let solves = ReplaySolves::default();

    let curve_a = line();
    let curve_b = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 2.0, 1.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    ));
    let surface_a = SurfaceGeometry::Solved(plane());
    let surface_b = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let surface_neg_zero = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(-0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    assert_ne!(
        solves.support_surface_stamp(&surface_a),
        solves.support_surface_stamp(&surface_neg_zero),
        "signed zero in surface origin must change the key"
    );

    let calls = Cell::new(0_usize);
    let s1 = solves.at_mark(&baseline, 30);
    let first = s1
        .support_deviation(
            s1.support_curve_stamp(&curve_a),
            s1.support_surface_stamp(&surface_a),
            || {
                calls.set(calls.get() + 1);
                Ok((0.125, true))
            },
        )
        .unwrap();
    assert_eq!(first, (0.125, true));
    assert_eq!(calls.get(), 1);

    let s2 = solves.at_mark(&baseline, 20);
    let repeat = s2
        .support_deviation(
            s2.support_curve_stamp(&curve_a),
            s2.support_surface_stamp(&surface_a),
            || {
                calls.set(calls.get() + 1);
                Ok((9.0, false))
            },
        )
        .unwrap();
    assert_eq!(repeat, (0.125, true));
    assert_eq!(calls.get(), 1, "cross-state unchanged geometry should hit");

    let changed_curve = s2
        .support_deviation(
            s2.support_curve_stamp(&curve_b),
            s2.support_surface_stamp(&surface_a),
            || {
                calls.set(calls.get() + 1);
                Ok((0.25, false))
            },
        )
        .unwrap();
    assert_eq!(changed_curve, (0.25, false));
    assert_eq!(calls.get(), 2);

    let arena = DecodeArena::new();
    let tight_policy = DecodePolicy {
        limits: ResourceLimits {
            max_entities: 0,
            max_retained_bytes: 0,
            ..ResourceLimits::default()
        },
    };
    let refused_ctx = DecodeContext::new(&arena, &tight_policy, DecodeDepth::Design);

    let err = s2
        .support_deviation(
            s2.support_curve_stamp(&curve_b),
            s2.support_surface_stamp(&surface_b),
            || {
                calls.set(calls.get() + 1);
                refused_ctx.admit_optional(0, 1, "support deviation probe")?;
                Ok((0.0, false))
            },
        )
        .unwrap_err();
    assert_eq!(err.operation, "support deviation probe");
    assert_eq!(calls.get(), 3);

    let after_refusal = s2
        .support_deviation(
            s2.support_curve_stamp(&curve_b),
            s2.support_surface_stamp(&surface_b),
            || {
                calls.set(calls.get() + 1);
                Ok((0.5, true))
            },
        )
        .unwrap();
    assert_eq!(after_refusal, (0.5, true));
    assert_eq!(calls.get(), 4, "refusal must not populate memo");

    let mut ir = crate::test_support::intersection::intersection_cube(1.0, 0.5).unwrap();
    let pcurve = SupportPcurve {
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
        ),
        parameter_range: None,
    };
    let proc_slot = ir
        .geometry
        .procedural_curves
        .iter()
        .position(|pc| {
            matches!(
                pc.definition(),
                ProceduralCurveDefinition::Intersection { .. }
            )
        })
        .unwrap();
    let proc_id = ir.geometry.procedural_curves[proc_slot].id.clone();
    let int_curve_id = ir
        .geometry
        .procedural_curve_owner(&proc_id)
        .unwrap()
        .clone();
    ir.geometry.procedural_curves[proc_slot].edit_definition(|definition| {
        if let ProceduralCurveDefinition::Intersection { context, .. } = definition {
            let sides = context.sides().clone();
            let updated =
                cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                    [
                        cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide {
                            surface: sides[0].surface.clone(),
                            pcurve: Some(pcurve),
                            ..cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide::new()
                        },
                        sides[1].clone(),
                    ],
                    context.parameter_range().endpoints(),
                    [Vec::new(), Vec::new(), Vec::new()],
                )
                .unwrap();
            *context = updated;
        }
    });

    let endpoint_key = |doc: &cadmpeg_ir::CadIr| -> CompactInputKey {
        let index = ModelIndex::build(doc);
        let owner = index.curves(int_curve_id.as_str(), StandardIndex).unwrap();
        let proc_curve = &doc.geometry.procedural_curves[proc_slot];
        let ProceduralCurveDefinition::Intersection { context, cache, .. } =
            proc_curve.definition()
        else {
            panic!("expected intersection curve");
        };
        let cache_fit = cache.as_ref().map(|c| c.fit_tolerance().get());
        CompactInputKey::from_support_endpoints(&index, owner, context, cache_fit).unwrap()
    };

    let ok_policy = DecodePolicy::default();
    let ok_ctx = DecodeContext::new(&arena, &ok_policy, DecodeDepth::Design);
    let key1 = endpoint_key(&ir);
    assert_eq!(s1.cached_support_endpoint_check(&ok_ctx, &key1), None);
    let ((), trace) = ok_ctx.record_trace(|| {
        ok_ctx.admit_optional(0, 1, "endpoint-check").unwrap();
    });
    s1.record_support_endpoint_check(&ok_ctx, key1, 0b11, trace);
    assert_eq!(s1.cached_support_endpoint_check(&ok_ctx, &key1), Some(0b11));
    assert_eq!(s2.cached_support_endpoint_check(&ok_ctx, &key1), Some(0b11));
    let zero_entity_policy = DecodePolicy {
        limits: ResourceLimits {
            max_entities: 0,
            ..ResourceLimits::default()
        },
    };
    let tight_ctx = DecodeContext::new(&arena, &zero_entity_policy, DecodeDepth::Design);
    assert_eq!(
        s2.cached_support_endpoint_check(&tight_ctx, &key1),
        None,
        "cached endpoint check must reject when ctx cannot afford its recorded trace"
    );

    let mut ir_tol = ir.clone();
    ir_tol.tolerances.linear = PositiveLength::new(ir.tolerances.linear.get() * 2.0).unwrap();
    let key_tol = endpoint_key(&ir_tol);
    assert_ne!(key_tol, key1);
    assert_eq!(s2.cached_support_endpoint_check(&ok_ctx, &key_tol), None);

    let mut ir_pcurve = ir.clone();
    ir_pcurve.geometry.procedural_curves[proc_slot].edit_definition(|definition| {
        if let ProceduralCurveDefinition::Intersection { context, .. } = definition {
            let sides = context.sides().clone();
            let mut pcurve2 = sides[0].pcurve.clone().unwrap();
            pcurve2.geometry = PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, 0.25), Point2::new(1.0, 0.0)).unwrap(),
            );
            *context = cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                [
                    cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide {
                        surface: sides[0].surface.clone(),
                        pcurve: Some(pcurve2),
                        ..cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide::new()
                    },
                    sides[1].clone(),
                ],
                context.parameter_range().endpoints(),
                [Vec::new(), Vec::new(), Vec::new()],
            )
            .unwrap();
        }
    });
    let key_pcurve = endpoint_key(&ir_pcurve);
    assert_ne!(key_pcurve, key1);
    assert_eq!(s2.cached_support_endpoint_check(&ok_ctx, &key_pcurve), None);

    let mut ir_surface = ir.clone();
    let target_surface_id = {
        let ProceduralCurveDefinition::Intersection { context, .. } =
            ir_surface.geometry.procedural_curves[proc_slot].definition()
        else {
            panic!("expected intersection curve");
        };
        context.sides()[0].surface.clone().unwrap()
    };
    let surface_slot = ir_surface
        .geometry
        .surfaces
        .iter_mut()
        .find(|s| s.id == target_surface_id)
        .unwrap();
    surface_slot.geometry = surface_b;
    let key_surface = endpoint_key(&ir_surface);
    assert_ne!(key_surface, key1);
    assert_eq!(
        s2.cached_support_endpoint_check(&ok_ctx, &key_surface),
        None
    );

    assert!(refused_ctx.retain_bytes(1, "fuse").is_err());
    assert!(refused_ctx.resource_refusal().is_some());
    assert_eq!(s2.cached_support_endpoint_check(&refused_ctx, &key1), None);
    let ((), refused_trace) = refused_ctx.record_trace(|| {});
    s2.record_support_endpoint_check(&refused_ctx, key_tol, 0b01, refused_trace);
    assert_eq!(s2.cached_support_endpoint_check(&ok_ctx, &key_tol), None);
}

#[test]
fn rail_starts_at_positive_step_preserves_serial_charge_and_refusal_order() {
    let mut baseline = StateBaseline::default();
    baseline.marks.extend([(10, 0), (20, 1)]);
    let baseline = Arc::new(baseline);
    let solves = ReplaySolves::default();
    let arena = DecodeArena::new();
    let key_of = |slot: u64| {
        let mut key = CompactInputKey::default();
        key.add([slot].into_iter()).unwrap();
        key
    };

    let warm_ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let warm = solves.at_mark(&baseline, 10);
    warm.rail_order(&warm_ctx, Some(key_of(1)), || {
        warm_ctx.admit_optional(0, 1, "rail-1")?;
        Ok(Some(1))
    })
    .unwrap();

    let tight = DecodePolicy {
        limits: ResourceLimits {
            max_entities: 2,
            ..ResourceLimits::default()
        },
    };
    let replay_ctx = DecodeContext::new(&arena, &tight, DecodeDepth::Design);
    let replay = solves.at_mark(&baseline, 20);
    let calls = std::sync::Mutex::new(Vec::new());
    let limit = ReplaySolves::rail_starts(
        Some(&replay),
        &replay_ctx,
        4,
        &[0u64, 1, 2],
        |ctx, &slot| {
            replay.rail_order(ctx, Some(key_of(slot)), || {
                calls.lock().unwrap().push(slot);
                let op = match slot {
                    0 => "rail-0",
                    1 => "rail-1",
                    _ => "rail-2",
                };
                ctx.admit_optional(0, 1, op)?;
                Ok(Some(usize::try_from(slot).unwrap()))
            })
        },
    )
    .unwrap_err();
    assert_eq!(limit.operation, "rail-2");
    assert!(calls.lock().unwrap().contains(&0));
    assert!(!calls.lock().unwrap().contains(&1));
}

#[test]
fn a_digest_scope_keeps_the_key_of_a_surface_and_restores_the_outer_scope() {
    let axis =
        || cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    let surface = |height: f64| {
        let pole = |x, y| Point3::new(x, y, height);
        NurbsSurface::new(
            axis(),
            axis(),
            NurbsPoleGrid::Polynomial {
                rows: vec![
                    vec![pole(0.0, 0.0), pole(0.0, 1.0)],
                    vec![pole(1.0, 0.0), pole(1.0, 1.0)],
                ],
            },
            false,
        )
        .unwrap()
    };
    let key = |surface: &NurbsSurface| {
        let mut key = CompactInputKey::default();
        key.nurbs_surface(surface).unwrap();
        key
    };
    let digests = || {
        SURFACE_DIGEST_CACHE
            .with_borrow(|cache| cache.as_ref().map(|(_, _, digests)| digests.len()))
    };
    let [first, second] = [surface(0.0), surface(1.0)];
    let plain = [key(&first), key(&second)];
    {
        let _outer = SurfaceDigestScope::for_surface(&first);
        for _ in 0..2 {
            assert_eq!([key(&first), key(&second)], plain);
            assert_eq!(digests(), Some(1));
        }
        {
            let _inner = SurfaceDigestScope::for_surface(&second);
            assert_eq!(digests(), Some(0));
            assert_eq!([key(&first), key(&second)], plain);
        }
        assert_eq!(digests(), Some(1));
    }
    assert_eq!(digests(), None);
}

#[test]
fn a_rolling_fit_is_solved_again_for_other_boundary_samples_only_on_a_closed_spine() {
    use cadmpeg_ir::geometry::analytic::CircleCurve;

    let solved = |solved| SurfaceGeometry::Solved(solved);
    let floor = solved(plane());
    let wall = solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let straight = line();
    let round = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .unwrap(),
    ));
    let vertices = [Point3::new(0.0, 1.0, 0.0), Point3::new(1.0, 1.0, 0.0)];
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    for (spine, fits) in [(&straight, 1), (&round, 2)] {
        let replay = ReplaySolves::default();
        let spines = blend_fit::SolvedSpines::default();
        for middle in [0.25, 0.75] {
            let boundary = [vertices[0], Point3::new(middle, 1.0, 0.0), vertices[1]];
            let points = FacePoints {
                vertices: &vertices,
                boundary: &boundary,
            };
            let sides = [Side::Surface(&floor), Side::Surface(&wall)];
            drop(
                ReplaySolves::fit_rolling(Some(&replay), &ctx, spine, sides, 1.0, points, &spines)
                    .unwrap(),
            );
        }
        assert_eq!(read_lock(&replay.shared.rolling).entries.len(), fits);
    }
}

#[test]
fn torus_parameter_frame_reversed_separates_key_sink_and_endpoint_mask() {
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::analytic::{CircleCurve, TorusSurface};
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
        SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, SurfaceId};
    use cadmpeg_ir::index::{ModelIndex, StandardIndex};
    use cadmpeg_ir::math::{Point2, Point3, Vector3};

    use crate::xt::emitted::project::site::clear_off_contract_support_pcurves_with_solves;

    let torus_surface = |parameter_frame_reversed: bool| {
        SolvedSurfaceGeometry::Torus(TorusSurface::with_parameter_frame_reversed(
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            cadmpeg_ir::scalar::OrthonormalFrame3::new(
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            cadmpeg_ir::scalar::PositiveLength::new(10.0).unwrap(),
            cadmpeg_ir::scalar::NonZeroLength::from(
                cadmpeg_ir::scalar::PositiveLength::new(2.0).unwrap(),
            ),
            parameter_frame_reversed,
        ))
    };
    let torus_endpoint_ir = |parameter_frame_reversed: bool| {
        let mut ir = CadIr::empty();
        let surface_id = SurfaceId::mint("test:torus:surface#1").unwrap();
        let curve_id = CurveId::mint("test:torus:curve#1").unwrap();
        let proc_id = ProceduralCurveId::mint("test:torus:proc#1").unwrap();
        ir.geometry.surfaces.push(Surface::new(
            surface_id.clone(),
            SurfaceGeometry::Solved(torus_surface(parameter_frame_reversed)),
        ));
        // Circle of radius 12 matches the positive torus at v=0 (major 10 + minor 2 = 12),
        // and misses the reversed-frame torus at v=0 (which evaluates to (u+pi, pi-v), radius 8).
        let circle = CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            12.0,
        )
        .unwrap();
        ir.geometry.curves.push(Curve {
            parameter_range: Some(
                cadmpeg_ir::scalar::IncreasingParameterInterval::new([0.0, 0.5]).unwrap(),
            ),
            ..Curve::new(
                curve_id,
                CurveGeometry::Procedural {
                    construction: proc_id.clone(),
                    cache: Some(SolvedCurveGeometry::Circle(circle)),
                },
            )
        });
        let pcurve = SupportPcurve {
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
            ),
            parameter_range: None,
        };
        let context = IntcurveSupportContext::try_new(
            [
                IntcurveSupportSide {
                    surface: Some(surface_id),
                    pcurve: Some(pcurve),
                    ..IntcurveSupportSide::new()
                },
                IntcurveSupportSide::new(),
            ],
            [0.0, 0.5],
            [Vec::new(), Vec::new(), Vec::new()],
        )
        .unwrap();
        ir.geometry.procedural_curves.push(ProceduralCurve::new(
            proc_id,
            ProceduralCurveDefinition::Intersection {
                context,
                asm: None,
                cache: None,
            },
        ));
        ir
    };
    let endpoint_key = |ir: &CadIr| {
        let index = ModelIndex::build(ir);
        let proc_curve = &ir.geometry.procedural_curves[0];
        let owner = index
            .curves(ir.geometry.curves[0].id.as_str(), StandardIndex)
            .unwrap();
        let ProceduralCurveDefinition::Intersection { context, .. } = proc_curve.definition()
        else {
            panic!("expected intersection curve");
        };
        CompactInputKey::from_support_endpoints(&index, owner, context, None).unwrap()
    };

    let pos_geom = torus_surface(false);
    let neg_geom = torus_surface(true);
    let mut pos_key = CompactInputKey::default();
    let mut neg_key = CompactInputKey::default();
    pos_key.surface(&pos_geom).unwrap();
    neg_key.surface(&neg_geom).unwrap();
    assert_ne!(
        pos_key, neg_key,
        "KeySink::surface must distinguish positive and reversed-frame tori"
    );

    let baseline = Arc::new(StateBaseline::for_test(&[(10, 0), (20, 1)]));
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);

    let pos_ir = torus_endpoint_ir(false);
    let neg_ir = torus_endpoint_ir(true);

    // Cold diagnostic control: real geometry answers differ.
    let mut pos_cold = pos_ir.clone();
    let mut neg_cold = neg_ir.clone();
    assert_eq!(
        clear_off_contract_support_pcurves_with_solves(&ctx, &mut pos_cold, None).unwrap(),
        0
    );
    assert_eq!(
        clear_off_contract_support_pcurves_with_solves(&ctx, &mut neg_cold, None).unwrap(),
        1
    );

    // Stamps and endpoint keys must not collide.
    let probe = ReplaySolves::default();
    assert_ne!(
        probe.support_surface_stamp(&SurfaceGeometry::Solved(pos_geom)),
        probe.support_surface_stamp(&SurfaceGeometry::Solved(neg_geom))
    );
    assert_ne!(endpoint_key(&pos_ir), endpoint_key(&neg_ir));

    // Order A: warming positive must not suppress clearing negative.
    let solves_pos_first = ReplaySolves::default();
    let mut a1 = pos_ir.clone();
    let mut a2 = neg_ir.clone();
    assert_eq!(
        clear_off_contract_support_pcurves_with_solves(
            &ctx,
            &mut a1,
            Some(&solves_pos_first.at_mark(&baseline, 10)),
        )
        .unwrap(),
        0
    );
    assert_eq!(
        clear_off_contract_support_pcurves_with_solves(
            &ctx,
            &mut a2,
            Some(&solves_pos_first.at_mark(&baseline, 20)),
        )
        .unwrap(),
        1
    );

    // Order B: warming negative must not clear positive.
    let solves_neg_first = ReplaySolves::default();
    let mut b1 = neg_ir;
    let mut b2 = pos_ir;
    assert_eq!(
        clear_off_contract_support_pcurves_with_solves(
            &ctx,
            &mut b1,
            Some(&solves_neg_first.at_mark(&baseline, 10)),
        )
        .unwrap(),
        1
    );
    assert_eq!(
        clear_off_contract_support_pcurves_with_solves(
            &ctx,
            &mut b2,
            Some(&solves_neg_first.at_mark(&baseline, 20)),
        )
        .unwrap(),
        0
    );
}

#[test]
fn rejected_lookup_point_chart_does_not_update_used_or_steer_eviction() {
    let key_word = |word: u64| {
        let mut key = CompactInputKey::default();
        key.add([word].into_iter()).unwrap();
        key
    };
    let point_chart_bytes_payload = |bytes: usize| -> PointChartSolve {
        let len = bytes / std::mem::size_of::<f64>();
        Some(Arc::from(vec![0.0_f64; len]))
    };

    let arena = DecodeArena::new();
    let generous = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let tight_policy = DecodePolicy {
        limits: ResourceLimits {
            max_entities: 0,
            ..ResourceLimits::default()
        },
    };
    let tight = DecodeContext::new(&arena, &tight_policy, DecodeDepth::Design);
    let solves = ReplaySolves::default();
    let payload = point_chart_bytes_payload(3 * 1024 * 1024);

    let (_, trace_a) = generous.record_trace(|| {
        generous.charge_entities(1, "point chart A").unwrap();
    });
    let (_, trace_b) = generous.record_trace(|| {});
    let key_a = key_word(1);
    let key_b = key_word(2);
    let key_c = key_word(3);
    solves.store_point_chart(&generous, key_a, payload.clone(), trace_a);
    solves.store_point_chart(&generous, key_b, payload.clone(), trace_b);

    solves.next_state();
    assert!(solves.lookup_point_chart(&tight, &key_a).is_none());
    let used_a = read_lock(&solves.shared.point_charts)
        .entries
        .get(&key_a)
        .unwrap()
        .used
        .load(Ordering::Relaxed);
    let used_b = read_lock(&solves.shared.point_charts)
        .entries
        .get(&key_b)
        .unwrap()
        .used
        .load(Ordering::Relaxed);
    assert_eq!(used_a, 0, "rejected lookup_point_chart must not bump used");
    assert_eq!(used_b, 0);

    // Accepted lookup bumps used so A survives instead of B.
    let state_2 = solves
        .shared
        .point_chart_budget
        .state
        .load(Ordering::Relaxed);
    assert_eq!(state_2, 1);
    assert!(solves.lookup_point_chart(&generous, &key_b).is_some());
    assert_eq!(
        read_lock(&solves.shared.point_charts)
            .entries
            .get(&key_b)
            .unwrap()
            .used
            .load(Ordering::Relaxed),
        state_2
    );

    let (_, trace_c) = generous.record_trace(|| {});
    solves.store_point_chart(&generous, key_c, payload, trace_c);
    let entries = read_lock(&solves.shared.point_charts);
    assert!(!entries.entries.contains_key(&key_a));
    assert!(entries.entries.contains_key(&key_b));
    assert!(entries.entries.contains_key(&key_c));
}

#[test]
fn rejected_lookup_intersection_support_uv_does_not_update_used() {
    use crate::xt::carrier::intersection::{SupportUv, SupportUvLane};
    use cadmpeg_ir::scalar::FiniteVector;

    let key_word = |word: u64| {
        let mut key = CompactInputKey::default();
        key.add([word].into_iter()).unwrap();
        key
    };
    let support_uv_bytes_payload = |bytes: usize| -> (SupportUv, usize) {
        let count = bytes / std::mem::size_of::<[f64; 2]>();
        let lane =
            SupportUvLane::from_checked(vec![FiniteVector::new([0.0, 0.0]).unwrap(); count], count)
                .expect("valid lane");
        ([Some(lane), None], 1)
    };

    for reject_via_can_charge in [true, false] {
        let arena = DecodeArena::new();
        let generous = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let tight_policy = DecodePolicy {
            limits: ResourceLimits {
                max_entities: 0,
                ..ResourceLimits::default()
            },
        };
        let tight = DecodeContext::new(&arena, &tight_policy, DecodeDepth::Design);
        let solves = ReplaySolves::default();
        let payload = support_uv_bytes_payload(384 * 1024);

        let (_, trace_a) = generous.record_trace(|| {
            if !reject_via_can_charge {
                generous.charge_entities(1, "support uv A").unwrap();
            }
        });
        let (_, trace_b) = generous.record_trace(|| {});
        let key_a = key_word(11);
        let key_b = key_word(12);
        let key_c = key_word(13);
        solves.store_intersection_support_uv(&generous, key_a, payload.clone(), trace_a);
        solves.store_intersection_support_uv(&generous, key_b, payload.clone(), trace_b);

        solves.next_state();
        let hit = if reject_via_can_charge {
            solves.lookup_intersection_support_uv(&generous, &key_a, |_| false)
        } else {
            solves.lookup_intersection_support_uv(&tight, &key_a, |_| true)
        };
        assert!(hit.is_none());
        let used_a = read_lock(&solves.shared.intersection_support_uvs)
            .entries
            .get(&key_a)
            .unwrap()
            .used
            .load(Ordering::Relaxed);
        assert_eq!(
            used_a, 0,
            "rejected lookup (can_charge_reject={reject_via_can_charge}) must not bump used"
        );

        // Accepted lookup on B bumps B's used so C evicts rejected-read A.
        assert!(solves
            .lookup_intersection_support_uv(&generous, &key_b, |_| true)
            .is_some());
        let (_, trace_c) = generous.record_trace(|| {});
        solves.store_intersection_support_uv(&generous, key_c, payload, trace_c);
        let entries = read_lock(&solves.shared.intersection_support_uvs);
        assert!(!entries.entries.contains_key(&key_a));
        assert!(entries.entries.contains_key(&key_b));
        assert!(entries.entries.contains_key(&key_c));
    }
}

#[test]
fn rejected_solve_guarded_does_not_update_used() {
    let key_word = |word: u64| {
        let mut key = CompactInputKey::default();
        key.add([word].into_iter()).unwrap();
        key
    };
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let solves = ReplaySolves::default();
    let key = key_word(77);
    let memo = &solves.shared.point_charts;
    let budget = &solves.shared.point_chart_budget;
    let val = budget
        .solve_guarded(
            (&ctx, None),
            (&[memo], memo),
            Some(key),
            |_, _| true,
            || Ok::<_, ()>(Some(Arc::from(vec![1.0_f64]))),
            |_| Some(8),
        )
        .unwrap();
    assert!(val.is_some());

    solves.next_state();
    let res = budget
        .solve_guarded(
            (&ctx, None),
            (&[memo], memo),
            Some(key),
            |_, _| false,
            || Ok::<_, ()>(None),
            |_| Some(0),
        )
        .unwrap();
    assert!(res.is_none());
    let used = read_lock(memo)
        .entries
        .get(&key)
        .unwrap()
        .used
        .load(Ordering::Relaxed);
    assert_eq!(used, 0, "rejected solve_guarded must not bump used");
}

#[test]
fn duplicate_store_point_chart_and_support_uv_do_not_evict_or_latch_exhausted() {
    use crate::xt::carrier::intersection::{SupportUv, SupportUvLane};
    use cadmpeg_ir::scalar::FiniteVector;

    let key_word = |word: u64| {
        let mut key = CompactInputKey::default();
        key.add([word].into_iter()).unwrap();
        key
    };
    let point_chart_bytes_payload = |bytes: usize| -> PointChartSolve {
        let len = bytes / std::mem::size_of::<f64>();
        Some(Arc::from(vec![0.0_f64; len]))
    };
    let support_uv_bytes_payload = |bytes: usize| -> (SupportUv, usize) {
        let count = bytes / std::mem::size_of::<[f64; 2]>();
        let lane =
            SupportUvLane::from_checked(vec![FiniteVector::new([0.0, 0.0]).unwrap(); count], count)
                .expect("valid lane");
        ([Some(lane), None], 1)
    };

    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);

    // 1. store_point_chart: duplicate publication must not evict older generation.
    {
        let solves = ReplaySolves::default();
        let p4 = point_chart_bytes_payload(4 * 1024 * 1024);
        let p3 = point_chart_bytes_payload(3 * 1024 * 1024);
        let (_, t1) = ctx.record_trace(|| {});
        let (_, t2) = ctx.record_trace(|| {});
        let (_, t3) = ctx.record_trace(|| {});
        let key_old = key_word(1);
        let key_cur = key_word(2);
        solves.store_point_chart(&ctx, key_old, p4, t1);
        solves.next_state();
        solves.store_point_chart(&ctx, key_cur, p3.clone(), t2);
        solves.store_point_chart(&ctx, key_cur, p3, t3);
        let entries = read_lock(&solves.shared.point_charts);
        assert!(entries.entries.contains_key(&key_old));
        assert!(entries.entries.contains_key(&key_cur));
    }

    // 2. store_point_chart: duplicate publication in full state must not latch exhausted.
    {
        let solves = ReplaySolves::default();
        let p4 = point_chart_bytes_payload(4 * 1024 * 1024);
        let p3 = point_chart_bytes_payload(3 * 1024 * 1024);
        let (_, t1) = ctx.record_trace(|| {});
        let (_, t2) = ctx.record_trace(|| {});
        let (_, t3) = ctx.record_trace(|| {});
        solves.store_point_chart(&ctx, key_word(1), p4, t1);
        solves.store_point_chart(&ctx, key_word(2), p3.clone(), t2);
        assert_eq!(lock(&solves.shared.point_chart_budget.held).exhausted, None);
        solves.store_point_chart(&ctx, key_word(2), p3, t3);
        assert_eq!(lock(&solves.shared.point_chart_budget.held).exhausted, None);
    }

    // 3. store_intersection_support_uv: duplicate publication must not evict or latch exhausted.
    {
        let solves = ReplaySolves::default();
        let p512 = support_uv_bytes_payload(512 * 1024);
        let p384 = support_uv_bytes_payload(384 * 1024);
        let (_, t1) = ctx.record_trace(|| {});
        let (_, t2) = ctx.record_trace(|| {});
        let (_, t3) = ctx.record_trace(|| {});
        solves.store_intersection_support_uv(&ctx, key_word(1), p512, t1);
        solves.next_state();
        solves.store_intersection_support_uv(&ctx, key_word(2), p384.clone(), t2);
        solves.store_intersection_support_uv(&ctx, key_word(2), p384, t3);
        assert!(read_lock(&solves.shared.intersection_support_uvs)
            .entries
            .contains_key(&key_word(1)));
    }
    {
        let solves = ReplaySolves::default();
        let p512 = support_uv_bytes_payload(512 * 1024);
        let p384 = support_uv_bytes_payload(384 * 1024);
        let (_, t1) = ctx.record_trace(|| {});
        let (_, t2) = ctx.record_trace(|| {});
        let (_, t3) = ctx.record_trace(|| {});
        solves.store_intersection_support_uv(&ctx, key_word(1), p512, t1);
        solves.store_intersection_support_uv(&ctx, key_word(2), p384.clone(), t2);
        solves.store_intersection_support_uv(&ctx, key_word(2), p384, t3);
        assert_eq!(
            lock(&solves.shared.intersection_support_uv_budget.held).exhausted,
            None
        );
    }
}

#[test]
fn try_warm_chart_arc_shared_skips_in_flight_warms_cold_and_propagates_refusal() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Barrier;

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let solves = ReplaySolves::default();
    let key_of = |tag: u64| {
        let mut key = CompactInputKey::default();
        key.add([tag].into_iter()).unwrap();
        key
    };
    let in_flight_key = key_of(1);
    let cold_key = key_of(2);
    let refused_key = key_of(3);

    // 1. An in-flight key is skipped without blocking.
    let started = Barrier::new(2);
    let release = Barrier::new(2);
    let warm_ran = AtomicBool::new(false);
    let worker_ran = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let solves_ref = &solves;
        let in_flight_ref = &in_flight_key;
        let started_ref = &started;
        let release_ref = &release;
        let worker_ran_ref = &worker_ran;
        let handle = scope.spawn(move || {
            let arena = DecodeArena::new();
            let policy = DecodePolicy::service();
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            solves_ref.chart_arc_shared(&ctx, Some(in_flight_ref.clone()), || {
                worker_ran_ref.fetch_add(1, Ordering::Relaxed);
                started_ref.wait();
                release_ref.wait();
                Ok(None)
            })
        });
        started.wait();
        let warmed = solves
            .try_warm_chart_arc_shared(&ctx, &in_flight_key, || {
                warm_ran.store(true, Ordering::Relaxed);
                Ok(None)
            })
            .expect("skipping in-flight must not fail");
        assert!(!warmed);
        assert!(!warm_ran.load(Ordering::Relaxed));
        release.wait();
        assert!(handle.join().unwrap().unwrap().is_none());
    });
    assert_eq!(worker_ran.load(Ordering::Relaxed), 1);

    // 2. A cold key is warmed once, then skipped on repeat warm and hit with 0 runs.
    let calls = AtomicUsize::new(0);
    assert!(solves
        .try_warm_chart_arc_shared(&ctx, &cold_key, || {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(None)
        })
        .unwrap());
    assert!(!solves
        .try_warm_chart_arc_shared(&ctx, &cold_key, || {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(None)
        })
        .unwrap());
    assert!(solves
        .chart_arc_shared(&ctx, Some(cold_key.clone()), || {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(None)
        })
        .unwrap()
        .is_none());
    assert_eq!(calls.load(Ordering::Relaxed), 1);

    // 3. A resource refusal propagates and is not cached.
    let tight_arena = DecodeArena::new();
    let mut tight_policy = DecodePolicy::service();
    tight_policy.limits = ResourceLimits {
        max_entities: 1,
        ..tight_policy.limits
    };
    let (tight_ctx, _) = DecodeContext::from_root_bytes(&[], &tight_arena, &tight_policy).unwrap();
    let err = solves
        .try_warm_chart_arc_shared(&tight_ctx, &refused_key, || {
            tight_ctx.charge_entities(2, "warm refusal")?;
            Ok(None)
        })
        .expect_err("refusal must propagate");
    assert!(matches!(err, CodecError::ResourceLimit(_)));
    let mut stored_key = refused_key.clone();
    stored_key.add([1].into_iter()).unwrap();
    assert!(!read_lock(&solves.shared.charts)
        .entries
        .contains_key(&stored_key));
}
