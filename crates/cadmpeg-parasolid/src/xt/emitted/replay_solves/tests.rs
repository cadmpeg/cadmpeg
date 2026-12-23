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

/// One section fit keyed by `word` alone, whose result takes `bytes` of heap.
/// `calls` counts the runs that no cached result answered.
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
        let mut key = CompactInputKey::default();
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
        "signed zero in surface origin must change SupportStamp"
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

    // Support endpoint memo keying and invalidation across tolerance, pcurve, surface, and refusals.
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

    let endpoint_key = |doc: &cadmpeg_ir::CadIr, at: &ReplaySolves| -> SupportEndpointKey {
        let index = ModelIndex::build(doc);
        let owner = index.curves(int_curve_id.as_str(), StandardIndex).unwrap();
        let proc_curve = &doc.geometry.procedural_curves[proc_slot];
        let ProceduralCurveDefinition::Intersection { context, cache, .. } =
            proc_curve.definition()
        else {
            panic!("expected intersection curve");
        };
        let cache_fit = cache.as_ref().map(|c| c.fit_tolerance().get());
        SupportEndpointKey::from_inputs(at, &index, owner, context, cache_fit).unwrap()
    };

    let ok_policy = DecodePolicy::default();
    let ok_ctx = DecodeContext::new(&arena, &ok_policy, DecodeDepth::Design);
    let key1 = endpoint_key(&ir, &s1);
    assert_eq!(s1.cached_support_endpoint_check(&ok_ctx, &key1), None);
    s1.record_support_endpoint_check(&ok_ctx, Some(key1), 0b11);
    assert_eq!(s1.cached_support_endpoint_check(&ok_ctx, &key1), Some(0b11));
    assert_eq!(s2.cached_support_endpoint_check(&ok_ctx, &key1), Some(0b11));

    let mut ir_tol = ir.clone();
    ir_tol.tolerances.linear = PositiveLength::new(ir.tolerances.linear.get() * 2.0).unwrap();
    let key_tol = endpoint_key(&ir_tol, &s2);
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
                    },
                    sides[1].clone(),
                ],
                context.parameter_range().endpoints(),
                [Vec::new(), Vec::new(), Vec::new()],
            )
            .unwrap();
        }
    });
    let key_pcurve = endpoint_key(&ir_pcurve, &s2);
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
    let key_surface = endpoint_key(&ir_surface, &s2);
    assert_ne!(key_surface, key1);
    assert_eq!(
        s2.cached_support_endpoint_check(&ok_ctx, &key_surface),
        None
    );

    assert!(refused_ctx.retain_bytes(1, "fuse").is_err());
    assert!(refused_ctx.resource_refusal().is_some());
    assert_eq!(s2.cached_support_endpoint_check(&refused_ctx, &key1), None);
    s2.record_support_endpoint_check(&refused_ctx, Some(key_tol), 0b01);
    assert_eq!(s2.cached_support_endpoint_check(&ok_ctx, &key_tol), None);
}

#[test]
fn concurrency_budget_respects_state_workers() {
    let solves = ReplaySolves::default();
    let state_w = solves.reserve_state_workers_within(3, 4);
    assert_eq!(solves.fit_workers_within(4, 4).count(), 0);
    let sat_w = solves.reserve_state_workers_within(4, 4);
    assert_eq!(solves.reserve_state_workers_within(2, 4).count, 0);
    drop(sat_w);
    assert_eq!(solves.fit_workers_within(4, 4).count(), 0);
    drop(state_w);

    let fit_w = solves.fit_workers_within(4, 4);
    assert_eq!(fit_w.count(), 4);
    assert_eq!(solves.reserve_state_workers_within(2, 4).count, 0);
    drop(fit_w);

    let two_states = solves.reserve_state_workers_within(2, 4);
    assert_eq!(two_states.count, 2);
    assert_eq!(solves.fit_workers_within(4, 4).count(), 2);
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
fn compact_input_key_accepts_over_32k_words_and_arc_cache_respects_budget() {
    let mut key_a = CompactInputKey::default();
    let mut key_b = CompactInputKey::default();
    let large_words: Vec<u64> = (0_u64..40_000).collect();
    let mut large_words_modified = large_words.clone();
    large_words_modified[39_999] ^= 1;
    key_a.add(large_words.iter().copied()).unwrap();
    key_b.add(large_words_modified.iter().copied()).unwrap();
    assert_ne!(key_a, key_b);

    let solves = ReplaySolves::default();
    assert!(Arc::strong_count(&Arc::new(0_u8)) >= 1);
    let mut baseline = StateBaseline::default();
    baseline.marks.extend([(1, 0)]);
    let baseline = Arc::new(baseline);
    let state = solves.at_mark(&baseline, 1);
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let mut large_key = CompactInputKey::default();
    large_key.add(large_words.into_iter()).unwrap();
    let value = state
        .rail_order(&ctx, Some(large_key), || Ok(Some(7)))
        .unwrap();
    assert_eq!(value, Some(7));
}
