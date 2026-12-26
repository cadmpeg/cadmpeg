// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{CoedgeUseCurve, EdgeEnds};
use cadmpeg_ir::units::FinitePoint3;

fn make_line_curve(id: &str, origin: Point3, dir: Vector3) -> Curve {
    Curve {
        id: CurveId::mint(id).unwrap(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(origin, dir).unwrap(),
        )),
        parameter_range: None,
        source_object: None,
    }
}

fn make_point(id: &str, pos: Point3) -> Point {
    Point::new(
        PointId::mint(id).unwrap(),
        FinitePoint3::new(pos).unwrap(),
        None,
    )
}

fn make_vertex(id: &str, point_id: &str) -> Vertex {
    Vertex {
        id: VertexId::mint(id).unwrap(),
        point: PointId::mint(point_id).unwrap(),
        tolerance: None,
    }
}

fn make_edge(id: &str, curve_id: &str, range: [f64; 2], v0: &str, v1: &str) -> Edge {
    Edge {
        id: EdgeId::mint(id).unwrap(),
        carrier: EdgeCarrier::new(Some(CurveId::mint(curve_id).unwrap()), Some(range)).unwrap(),
        ends: Some(EdgeEnds::new(
            VertexId::mint(v0).unwrap(),
            VertexId::mint(v1).unwrap(),
        )),
        tolerance: None,
    }
}

/// Builds a spring curve whose solved NURBS line spans x in [0, 10] for t in [0, 10],
/// with a support pcurve on z=0 plane matching x in [0, 5] at t in [0, 5], and diverging
/// for t > 5 (e.g., pcurve maps t=10 to x=50 instead of x=10).
///
/// - When `curve_use_hull` is `[0, 5]`: endpoints match -> NO replacement / NO spring note.
/// - When `curve_use_hull` is `[0, 10]`: endpoint t=10 misses -> pcurve stripped & `SpringPcurve` note!
fn make_spring_fixture() -> (Curve, Surface, ProceduralCurve) {
    let curve_id = CurveId::mint("f3d:brep:curve#spring").unwrap();
    let proc_id = ProceduralCurveId::mint("f3d:brep:construction#spring").unwrap();
    let surf_id = SurfaceId::mint("f3d:brep:surface#plane").unwrap();

    // Solved curve: linear NURBS x(t) = t on [0, 10].
    let curve = Curve {
        id: curve_id.clone(),
        geometry: CurveGeometry::Procedural {
            construction: proc_id.clone(),
            cache: Some(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    1,
                    vec![0.0, 0.0, 10.0, 10.0],
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)],
                    None,
                    false,
                )
                .unwrap(),
            )),
        },
        parameter_range: Some(IncreasingParameterInterval::new([0.0, 10.0]).unwrap()),
        source_object: None,
    };

    let surface: Surface = json::from_value(cadmpeg_core::json!({
        "id": surf_id.as_str(),
        "geometry": {
            "kind": "solved",
            "value": {
                "kind": "plane",
                "origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
                "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0}
            }
        }
    }))
    .unwrap();

    // Piecewise linear NURBS pcurve on [0, 10] with knot at 5.0:
    // t in [0, 5] -> (u=t, v=0) [exact match!]
    // t = 10 -> (u=50, v=0) [misses curve(10) = (10, 0, 0) by 40mm!]
    let def: ProceduralCurveDefinition = json::from_value(cadmpeg_core::json!({
        "kind": "spring",
        "direction": 0,
        "layout": {
            "kind": "cache_first",
            "context": {
                "sides": [
                    {
                        "surface": surf_id.as_str(),
                        "pcurve": {
                            "geometry": {
                                "kind": "nurbs",
                                "degree": 1,
                                "knots": [0.0, 0.0, 5.0, 10.0, 10.0],
                                "periodic": false,
                                "poles": {
                                    "kind": "polynomial",
                                    "points": [
                                        {"u": 0.0, "v": 0.0},
                                        {"u": 5.0, "v": 0.0},
                                        {"u": 50.0, "v": 0.0}
                                    ]
                                }
                            }
                        }
                    },
                    {}
                ],
                "parameter_range": [0.0, 10.0],
                "discontinuities": [[], [], []]
            },
            "form": {
                "revision": 23000,
                "cache": {"kind": "solved_cache", "fit_tolerance": 0.0},
                "support_bounds": [[null, null, null, null], [null, null, null, null]],
                "solved_range": [null, null],
                "extension": 0
            }
        }
    }))
    .unwrap();

    let proc_curve = ProceduralCurve::new(proc_id, def);
    (curve, surface, proc_curve)
}

#[test]
fn point_only_edit_on_unchanged_line_edge_updates_projection_and_off_carrier_notes() {
    // T13: Point-only edit on an unchanged ordinary line edge invalidates ONLY that
    // affected edge via Point -> Vertex -> Edge reverse deps, recomputing from raw
    // pre-admission Edge.param_range and updating both param_range and LineEndpointOffCarrier.
    crate::test_support::with_decode_context(|ctx| {
        let mut state = RetentionAdmissionState::new(Tolerances::default());

        // Unrelated line edge that MUST NOT be re-projected when p1 moves.
        state.upsert_curve(make_line_curve(
            "f3d:brep:curve#other",
            Point3::new(0.0, 100.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        ));
        state.upsert_point(make_point(
            "f3d:brep:point#o0",
            Point3::new(0.0, 100.0, 0.0),
        ));
        state.upsert_point(make_point(
            "f3d:brep:point#o1",
            Point3::new(5.0, 100.0, 0.0),
        ));
        state.upsert_vertex(make_vertex("f3d:brep:vertex#o0", "f3d:brep:point#o0"));
        state.upsert_vertex(make_vertex("f3d:brep:vertex#o1", "f3d:brep:point#o1"));
        state.upsert_edge(make_edge(
            "f3d:brep:edge#other",
            "f3d:brep:curve#other",
            [0.0, 5.0],
            "f3d:brep:vertex#o0",
            "f3d:brep:vertex#o1",
        ));

        // Target line edge: origin (10, 0, 0), dir (1, 0, 0), stored range [-2, 4].
        state.upsert_curve(make_line_curve(
            "f3d:brep:curve#line",
            Point3::new(10.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        ));
        state.upsert_point(make_point("f3d:brep:point#0", Point3::new(8.0, 0.0, 0.0)));
        state.upsert_point(make_point("f3d:brep:point#1", Point3::new(14.0, 0.0, 0.0)));
        state.upsert_vertex(make_vertex("f3d:brep:vertex#0", "f3d:brep:point#0"));
        state.upsert_vertex(make_vertex("f3d:brep:vertex#1", "f3d:brep:point#1"));
        let target_edge_id = EdgeId::mint("f3d:brep:edge#line").unwrap();
        state.upsert_edge(make_edge(
            "f3d:brep:edge#line",
            "f3d:brep:curve#line",
            [-2.0, 4.0],
            "f3d:brep:vertex#0",
            "f3d:brep:vertex#1",
        ));

        // Step 1: exact match -> 0 projected, 0 notes.
        let out1 = state.admit(ctx).unwrap();
        assert_eq!(out1.projected_ends, 0);
        assert!(out1.notes.is_empty());
        assert_eq!(
            state
                .admitted_edge(&target_edge_id)
                .unwrap()
                .param_range()
                .unwrap()
                .get(),
            [-2.0, 4.0]
        );

        // Step 2: Point-only edit moving point#1 off the line to (20, 1, 0).
        // Edge & Vertex are UNCHANGED!
        state.reset_counters();
        state.upsert_point(make_point("f3d:brep:point#1", Point3::new(20.0, 1.0, 0.0)));
        let out2 = state.admit(ctx).unwrap();
        assert_eq!(
            state.counters().edge_projections,
            1,
            "only the 1 affected edge re-projected"
        );
        assert_eq!(out2.projected_ends, 1);
        assert_eq!(
            state
                .admitted_edge(&target_edge_id)
                .unwrap()
                .param_range()
                .unwrap()
                .get(),
            [-2.0, 10.0]
        );
        assert_eq!(
            out2.notes,
            vec![Note::LineEndpointOffCarrier {
                edge: "f3d:brep:edge#line".to_owned(),
                end: 1,
                retained: false,
            }]
        );

        // Step 3: Point-only edit moving point#1 back to (14, 0, 0).
        // MUST recompute from RAW pre-admission [-2, 4] (NOT previously projected [-2, 10]!),
        // clearing both projected_ends and LineEndpointOffCarrier notes!
        state.reset_counters();
        state.upsert_point(make_point("f3d:brep:point#1", Point3::new(14.0, 0.0, 0.0)));
        let out3 = state.admit(ctx).unwrap();
        assert_eq!(state.counters().edge_projections, 1);
        assert_eq!(out3.projected_ends, 0);
        assert!(out3.notes.is_empty());
        assert_eq!(
            state
                .admitted_edge(&target_edge_id)
                .unwrap()
                .param_range()
                .unwrap()
                .get(),
            [-2.0, 4.0]
        );
    });
}

#[test]
fn spring_supports_trim_edits_both_directions_and_second_edge_hull_with_trace_replay() {
    // T13: Edge trim-only edits [0, 5] <-> [0, 10] AND second edge joining/leaving carrier
    // invalidate curve_use_hull and ALWAYS re-evaluate from RAW spring definition, while
    // unchanged steps hit the spring cache and replay DecodeTrace!
    crate::test_support::with_decode_context(|ctx| {
        let (curve, surface, proc_curve) = make_spring_fixture();
        let curve_id = curve.id.clone();
        let proc_id = proc_curve.id.clone();

        let mut state = RetentionAdmissionState::new(Tolerances::default());
        state.upsert_surface(surface);
        state.upsert_curve(curve);
        state.upsert_procedural_curve(Some(curve_id.clone()), proc_curve);

        let e1_id = EdgeId::mint("f3d:brep:edge#1").unwrap();
        let e2_id = EdgeId::mint("f3d:brep:edge#2").unwrap();

        // Step 1: Edge 1 trim [0, 5] -> endpoints match -> NO spring replacement.
        state.upsert_edge(Edge {
            id: e1_id.clone(),
            carrier: EdgeCarrier::new(Some(curve_id.clone()), Some([0.0, 5.0])).unwrap(),
            ends: None,
            tolerance: None,
        });
        let usage_before_miss = ctx.usage();
        let out1 = state.admit(ctx).unwrap();
        let usage_after_miss = ctx.usage();
        assert!(out1.notes.is_empty());
        assert!(out1.replaced_springs.is_empty());
        assert_eq!(state.counters().spring_evals, 1);
        assert_eq!(state.counters().spring_cache_hits, 0);

        // Step 1b: Re-admitting with unchanged inputs hits spring cache & replays exact DecodeTrace!
        let out1b = state.admit(ctx).unwrap();
        let usage_after_hit = ctx.usage();
        assert_eq!(out1b, out1);
        assert_eq!(state.counters().spring_evals, 1);
        assert_eq!(state.counters().spring_cache_hits, 1);
        assert_eq!(
            usage_after_hit.entities - usage_after_miss.entities,
            usage_after_miss.entities - usage_before_miss.entities,
            "spring cache hit must replay exact entity charges"
        );
        assert_eq!(
            usage_after_hit.retained - usage_after_miss.retained,
            usage_after_miss.retained - usage_before_miss.retained,
            "spring cache hit must replay exact retained-byte charges"
        );

        // Step 2: Trim-only edit [0, 5] -> [0, 10] -> endpoint 10 misses -> stripped!
        state.upsert_edge(Edge {
            id: e1_id.clone(),
            carrier: EdgeCarrier::new(Some(curve_id.clone()), Some([0.0, 10.0])).unwrap(),
            ends: None,
            tolerance: None,
        });
        let out2 = state.admit(ctx).unwrap();
        assert_eq!(out2.replaced_springs, vec![proc_id.clone()]);
        assert_eq!(
            out2.notes,
            vec![Note::SpringPcurve {
                curve: proc_id.as_str().to_owned(),
            }]
        );
        let ProceduralCurveDefinition::Spring(admitted_s2) = state
            .admitted_procedural_curve(&proc_id)
            .unwrap()
            .definition()
        else {
            panic!("spring");
        };
        assert!(admitted_s2.support_context().sides()[0].pcurve.is_none());

        // Step 3: Trim-only edit BACK [0, 10] -> [0, 5]!
        // MUST evaluate from RAW spring definition (whose pcurve is STILL present!) so
        // pcurve is restored and NO spring note is emitted!
        state.upsert_edge(Edge {
            id: e1_id.clone(),
            carrier: EdgeCarrier::new(Some(curve_id.clone()), Some([0.0, 5.0])).unwrap(),
            ends: None,
            tolerance: None,
        });
        let out3 = state.admit(ctx).unwrap();
        assert!(out3.replaced_springs.is_empty());
        assert!(out3.notes.is_empty());
        let ProceduralCurveDefinition::Spring(admitted_s3) = state
            .admitted_procedural_curve(&proc_id)
            .unwrap()
            .definition()
        else {
            panic!("spring");
        };
        assert!(
            admitted_s3.support_context().sides()[0].pcurve.is_some(),
            "pcurve must be preserved from RAW spring definition after trim shrinks back"
        );

        // Step 4: Second edge joins carrier with range [5, 10] -> hull widens to [0, 10] -> stripped!
        state.upsert_edge(Edge {
            id: e2_id.clone(),
            carrier: EdgeCarrier::new(Some(curve_id.clone()), Some([5.0, 10.0])).unwrap(),
            ends: None,
            tolerance: None,
        });
        let out4 = state.admit(ctx).unwrap();
        assert_eq!(out4.replaced_springs, vec![proc_id.clone()]);
        assert_eq!(
            out4.notes,
            vec![Note::SpringPcurve {
                curve: proc_id.as_str().to_owned(),
            }]
        );

        // Step 5: Second edge leaves carrier -> hull shrinks back to [0, 5] -> passes again!
        state.remove_edge(&e2_id);
        let out5 = state.admit(ctx).unwrap();
        assert!(out5.replaced_springs.is_empty());
        assert!(out5.notes.is_empty());
    });
}

#[test]
fn multi_curve_and_multi_source_emit_exact_baseline_edge_support_spring_order() {
    // T13: Curve c1 produces a SpringPcurve note, Curve c2 produces a SupportChart note,
    // and an edge produces a LineEndpointOffCarrier note.
    // Baseline order MUST be: all edge notes -> all support notes -> all spring notes,
    // source by source (even though c1 precedes c2 in procedural_curves!).
    crate::test_support::with_decode_context(|ctx| {
        let build_source = |tag: &str| -> SourceAdmissionOutput {
            let mut state = RetentionAdmissionState::new(Tolerances::default());

            // 1. Spring curve c1 (placed FIRST in procedural_curves!).
            let (mut spring_curve, surface, mut spring_proc) = make_spring_fixture();
            spring_curve.id = CurveId::mint(format!("f3d:{tag}:curve#c1")).unwrap();
            spring_proc.id = ProceduralCurveId::mint(format!("f3d:{tag}:proc#c1")).unwrap();
            if let CurveGeometry::Procedural { construction, .. } = &mut spring_curve.geometry {
                *construction = spring_proc.id.clone();
            }
            state.upsert_surface(surface);
            state.upsert_curve(spring_curve.clone());
            state.upsert_procedural_curve(Some(spring_curve.id.clone()), spring_proc.clone());
            state.upsert_edge(Edge {
                id: EdgeId::mint(format!("f3d:{tag}:edge#spring")).unwrap(),
                carrier: EdgeCarrier::new(Some(spring_curve.id.clone()), Some([0.0, 10.0]))
                    .unwrap(),
                ends: None,
                tolerance: None,
            });

            // 2. Support-note curve c2 (placed SECOND in procedural_curves!).
            let c2_ir = cadmpeg_test_support::intersection::unbound_support(false, true);
            let mut c2_proc = c2_ir.geometry.procedural_curves[0].clone();
            c2_proc.id = ProceduralCurveId::mint(format!("f3d:{tag}:proc#c2")).unwrap();
            state.upsert_procedural_curve(None, c2_proc);

            // 3. Off-carrier line edge (placed AFTER spring edge).
            let line_cid = format!("f3d:{tag}:curve#line");
            let p0 = format!("f3d:{tag}:point#0");
            let p1 = format!("f3d:{tag}:point#1");
            let v0 = format!("f3d:{tag}:vertex#0");
            let v1 = format!("f3d:{tag}:vertex#1");
            let eid = format!("f3d:{tag}:edge#line");
            state.upsert_curve(make_line_curve(
                &line_cid,
                Point3::new(10.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            ));
            state.upsert_point(make_point(&p0, Point3::new(8.0, 0.0, 0.0)));
            state.upsert_point(make_point(&p1, Point3::new(20.0, 1.0, 0.0)));
            state.upsert_vertex(make_vertex(&v0, &p0));
            state.upsert_vertex(make_vertex(&v1, &p1));
            state.upsert_edge(make_edge(&eid, &line_cid, [-2.0, 4.0], &v0, &v1));

            let out = state.admit(ctx).unwrap();
            SourceAdmissionOutput {
                projected_ends: out.projected_ends,
                notes: out.notes,
            }
        };

        let src_a = build_source("srca");
        assert_eq!(
            src_a.notes,
            vec![
                Note::LineEndpointOffCarrier {
                    edge: "f3d:srca:edge#line".to_owned(),
                    end: 1,
                    retained: false,
                },
                Note::SupportChart {
                    curve: "f3d:srca:proc#c2".to_owned(),
                    side: 0,
                },
                Note::SpringPcurve {
                    curve: "f3d:srca:proc#c1".to_owned(),
                },
            ]
        );

        let src_b = build_source("srcb");
        let (total_projected, merged) = merge_multi_source_notes(&[src_a, src_b]);
        assert_eq!(total_projected, 2);
        assert_eq!(
            merged,
            vec![
                // Source A: edge -> support -> spring
                Note::LineEndpointOffCarrier {
                    edge: "f3d:srca:edge#line".to_owned(),
                    end: 1,
                    retained: false,
                },
                Note::SupportChart {
                    curve: "f3d:srca:proc#c2".to_owned(),
                    side: 0,
                },
                Note::SpringPcurve {
                    curve: "f3d:srca:proc#c1".to_owned(),
                },
                // Source B: edge -> support -> spring
                Note::LineEndpointOffCarrier {
                    edge: "f3d:srcb:edge#line".to_owned(),
                    end: 1,
                    retained: false,
                },
                Note::SupportChart {
                    curve: "f3d:srcb:proc#c2".to_owned(),
                    side: 0,
                },
                Note::SpringPcurve {
                    curve: "f3d:srcb:proc#c1".to_owned(),
                },
            ]
        );
    });
}

#[test]
fn reversed_zero_to_two_subset_localizes_with_plus_two_shift_and_full_patch_prefix_schedule() {
    // T14: Reversed subset [0, 2] has first == 0, sense == false => shift = +2.0.
    // Verifies per-owner incremental localization on Curve knots/range, Edge param_range,
    // and Coedge use_curve.parameter_range, plus FullPatch post-admission member prefixing.
    crate::test_support::with_decode_context(|ctx| {
        let curve_id = CurveId::mint("f3d:brep:curve#sub").unwrap();
        let proc_id = ProceduralCurveId::mint("f3d:brep:proc#sub").unwrap();
        let edge_id = EdgeId::mint("f3d:brep:edge#sub").unwrap();
        let coedge_id = CoedgeId::mint("f3d:brep:coedge#sub").unwrap();

        let raw_curve = Curve {
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    1,
                    vec![-2.0, -2.0, 0.0, 0.0],
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
                    None,
                    false,
                )
                .unwrap(),
            )),
            parameter_range: Some(IncreasingParameterInterval::new([-2.0, 0.0]).unwrap()),
            source_object: None,
        };
        let subset_def: ProceduralCurveDefinition = json::from_value(cadmpeg_core::json!({
            "kind": "subset",
            "source": "f3d:brep:curve#base",
            "parameter_range": [0.0, 2.0],
            "sense": false
        }))
        .unwrap();
        let proc_curve = ProceduralCurve::new(proc_id.clone(), subset_def);
        assert_eq!(subset_shift(&proc_curve), Some(2.0));

        let raw_edge = Edge {
            id: edge_id.clone(),
            carrier: EdgeCarrier::new(Some(curve_id.clone()), Some([-2.0, 0.0])).unwrap(),
            ends: None,
            tolerance: None,
        };
        let raw_coedge = Coedge {
            id: coedge_id.clone(),
            owner_loop: cadmpeg_ir::ids::LoopId::mint("f3d:brep:loop#1").unwrap(),
            edge: edge_id.clone(),
            sense: cadmpeg_ir::topology::Sense::Forward,
            radial_next: coedge_id.clone(),
            pcurves: Vec::new(),
            use_curve: Some(CoedgeUseCurve {
                curve: curve_id.clone(),
                parameter_range: ParameterInterval::new([-2.0, 0.0]).unwrap(),
            }),
        };

        let mut state = RetentionAdmissionState::new(Tolerances::default());
        state.upsert_curve(raw_curve.clone());
        state.upsert_edge(raw_edge.clone());
        state.upsert_coedge(raw_coedge.clone());
        state.upsert_procedural_curve(Some(curve_id.clone()), proc_curve.clone());

        let mut topo = Topology::default();
        topo.curves.push(raw_curve);
        topo.edges.push(raw_edge);
        topo.coedges.push(raw_coedge);
        topo.procedural_curves.push(proc_curve);

        let mut unknowns = Vec::new();
        let outcome = state
            .run_full_patch_schedule(ctx, &mut topo, &mut unknowns, 0, "m1/")
            .unwrap();
        assert_eq!(outcome.projected_ends, 0);
        assert!(outcome.notes.is_empty());
        assert_eq!(state.counters().subset_curve_localizations, 1);
        assert_eq!(state.counters().subset_edge_localizations, 1);
        assert_eq!(state.counters().subset_coedge_localizations, 1);

        // Post-admission localized parameters shifted by +2.0: [-2, 0] -> [0, 2],
        // AND attached as `CurveGeometry::Procedural { construction, cache: Some(Nurbs) }`!
        assert_eq!(topo.curves[0].id.as_str(), "f3d:m1/brep:curve#sub");
        assert_eq!(
            topo.curves[0].parameter_range.unwrap().endpoints(),
            [0.0, 2.0]
        );
        let CurveGeometry::Procedural {
            construction,
            cache: Some(SolvedCurveGeometry::Nurbs(nurbs)),
        } = &topo.curves[0].geometry
        else {
            panic!("expected attached procedural subset curve with NURBS cache");
        };
        assert_eq!(construction.as_str(), "f3d:m1/brep:proc#sub");
        assert_eq!(nurbs.knots().as_slice(), &[0.0, 0.0, 2.0, 2.0]);
        assert_eq!(topo.edges[0].id.as_str(), "f3d:m1/brep:edge#sub");
        assert_eq!(topo.edges[0].param_range().unwrap().get(), [0.0, 2.0]);
        assert_eq!(
            topo.coedges[0]
                .use_curve
                .as_ref()
                .unwrap()
                .parameter_range
                .endpoints(),
            [0.0, 2.0]
        );

        // Unlocalized internal state still keeps unprefixed IDs and exact localized curves.
        assert_eq!(
            state
                .localized_curve(&curve_id)
                .unwrap()
                .parameter_range
                .unwrap()
                .endpoints(),
            [0.0, 2.0]
        );
        assert_eq!(
            state
                .admitted_edge(&edge_id)
                .unwrap()
                .param_range()
                .unwrap()
                .get(),
            [0.0, 2.0]
        );
        assert_eq!(
            state
                .localized_coedge(&coedge_id)
                .unwrap()
                .use_curve
                .as_ref()
                .unwrap()
                .parameter_range
                .endpoints(),
            [0.0, 2.0]
        );
    });
}

#[test]
fn admits_tracker_rejects_duplicate_and_conflicting_procedural_constructions() {
    // T14: Duplicate procedural construction IDs, duplicate owning carriers, and
    // conflicting carrier references are all rejected cleanly, and removing the
    // offending record restores validity.
    let mut tracker = AdmitsTracker::new();

    let c1_id = CurveId::mint("f3d:brep:curve#1").unwrap();
    let c2_id = CurveId::mint("f3d:brep:curve#2").unwrap();
    let pc1_id = ProceduralCurveId::mint("f3d:brep:proc#1").unwrap();
    let pc2_id = ProceduralCurveId::mint("f3d:brep:proc#2").unwrap();

    let make_proc_curve = |id: &ProceduralCurveId| {
        ProceduralCurve::new(
            id.clone(),
            ProceduralCurveDefinition::Exact {
                cache: Some(LegacyCache::try_new(0.0).unwrap()),
            },
        )
    };
    let make_carrier = |cid: &CurveId, pcid: &ProceduralCurveId| Curve {
        id: cid.clone(),
        geometry: CurveGeometry::Procedural {
            construction: pcid.clone(),
            cache: None,
        },
        parameter_range: None,
        source_object: None,
    };

    let c1 = make_carrier(&c1_id, &pc1_id);
    let c2_conflict = make_carrier(&c2_id, &pc1_id);
    let pc1 = make_proc_curve(&pc1_id);
    let pc2 = make_proc_curve(&pc2_id);

    // Valid single owner.
    tracker.add_curve_carrier(&c1);
    tracker.add_procedural_curve(&c1_id, &pc1);
    assert_eq!(tracker.validate(), Ok(()));

    // 1. Conflicting carrier: c2 also states pc1 which belongs to c1.
    tracker.add_curve_carrier(&c2_conflict);
    assert_eq!(
        tracker.validate(),
        Err(AdmitsConflict::ConflictingCurveCarrier {
            construction: pc1_id.as_str().to_owned(),
            expected_owner: c1_id.as_str().to_owned(),
        })
    );
    tracker.remove_curve_carrier(&c2_conflict);
    assert_eq!(tracker.validate(), Ok(()));

    // 2. Duplicate procedural construction ID.
    tracker.add_procedural_curve(&c2_id, &pc1);
    assert_eq!(
        tracker.validate(),
        Err(AdmitsConflict::DuplicateProceduralCurve(
            pc1_id.as_str().to_owned()
        ))
    );
    tracker.remove_procedural_curve(&c2_id, &pc1);
    assert_eq!(tracker.validate(), Ok(()));

    // 3. Duplicate owner carrier: c1 owns both pc1 and pc2.
    tracker.add_procedural_curve(&c1_id, &pc2);
    assert!(matches!(
        tracker.validate(),
        Err(AdmitsConflict::DuplicateCurveOwner { ref owner, .. }) if owner == c1_id.as_str()
    ));
    tracker.remove_procedural_curve(&c1_id, &pc2);
    assert_eq!(tracker.validate(), Ok(()));
    assert_eq!(tracker.curves.carrier_conflicts, 0);
}

#[test]
fn full_patch_attaches_pre_attachment_subset_and_spring_carriers_and_admits_spring() {
    // Verifies FullPatch runs: localize -> charge_entities -> attach_constructions ->
    // admit (including spring_supports on a pre-attachment raw Solved spring curve!) ->
    // post-admission member prefixing.
    crate::test_support::with_decode_context(|ctx| {
        let sub_curve_id = CurveId::mint("f3d:brep:curve#sub").unwrap();
        let sub_proc_id = ProceduralCurveId::mint("f3d:brep:proc#sub").unwrap();
        let sub_raw_curve = Curve {
            id: sub_curve_id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    1,
                    vec![-2.0, -2.0, 0.0, 0.0],
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
                    None,
                    false,
                )
                .unwrap(),
            )),
            parameter_range: Some(IncreasingParameterInterval::new([-2.0, 0.0]).unwrap()),
            source_object: None,
        };
        let sub_proc = ProceduralCurve::new(
            sub_proc_id.clone(),
            json::from_value(cadmpeg_core::json!({
                "kind": "subset",
                "source": "f3d:brep:curve#base",
                "parameter_range": [0.0, 2.0],
                "sense": false
            }))
            .unwrap(),
        );

        // Pre-attachment raw Solved spring curve (NOT yet CurveGeometry::Procedural!).
        let (attached_spring_curve, surface, spring_proc) = make_spring_fixture();
        let spring_curve_id = attached_spring_curve.id.clone();
        let spring_proc_id = spring_proc.id.clone();
        let CurveGeometry::Procedural {
            cache: Some(solved_spring_geom),
            ..
        } = attached_spring_curve.geometry
        else {
            panic!("spring fixture has solved cache");
        };
        let spring_raw_curve = Curve {
            id: spring_curve_id.clone(),
            geometry: CurveGeometry::Solved(solved_spring_geom),
            parameter_range: attached_spring_curve.parameter_range,
            source_object: None,
        };
        let spring_edge = Edge {
            id: EdgeId::mint("f3d:brep:edge#spring").unwrap(),
            carrier: EdgeCarrier::new(Some(spring_curve_id.clone()), Some([0.0, 10.0])).unwrap(),
            ends: None,
            tolerance: None,
        };

        let mut state = RetentionAdmissionState::new(Tolerances::default());
        state.upsert_surface(surface.clone());
        state.upsert_curve(sub_raw_curve.clone());
        state.upsert_procedural_curve(Some(sub_curve_id.clone()), sub_proc.clone());
        state.upsert_curve(spring_raw_curve.clone());
        state.upsert_procedural_curve(Some(spring_curve_id.clone()), spring_proc.clone());
        state.upsert_edge(spring_edge.clone());

        let mut topo = Topology::default();
        topo.surfaces.push(surface);
        topo.curves.push(sub_raw_curve);
        topo.curves.push(spring_raw_curve);
        topo.edges.push(spring_edge);
        topo.procedural_curves.push(sub_proc);
        topo.procedural_curves.push(spring_proc);

        let mut unknowns = Vec::new();
        let outcome = state
            .run_full_patch_schedule(ctx, &mut topo, &mut unknowns, 0, "m2/")
            .unwrap();

        // Both curves MUST be attached as CurveGeometry::Procedural with member prefix!
        assert!(matches!(
            &topo.curves[0].geometry,
            CurveGeometry::Procedural {
                construction,
                cache: Some(SolvedCurveGeometry::Nurbs(nurbs)),
            } if construction.as_str() == "f3d:m2/brep:proc#sub"
                && nurbs.knots().as_slice() == [0.0, 0.0, 2.0, 2.0]
        ));
        assert!(matches!(
            &topo.curves[1].geometry,
            CurveGeometry::Procedural {
                construction,
                cache: Some(SolvedCurveGeometry::Nurbs(_)),
            } if construction.as_str() == "f3d:m2/brep:construction#spring"
        ));

        // Pre-attachment Spring MUST NOT be skipped: unresolved pcurve stripped + prefixed note!
        assert_eq!(outcome.replaced_springs, vec![spring_proc_id]);
        assert_eq!(
            outcome.notes,
            vec![Note::SpringPcurve {
                curve: "f3d:m2/brep:construction#spring".to_owned(),
            }]
        );
        let ProceduralCurveDefinition::Spring(admitted_spring) =
            topo.procedural_curves[1].definition()
        else {
            panic!("spring");
        };
        assert!(admitted_spring.support_context().sides()[0]
            .pcurve
            .is_none());

        // Missing owner is cleanly rejected by FullPatch attachment.
        let mut missing_owner_state = RetentionAdmissionState::new(Tolerances::default());
        let orphan_pc = ProceduralCurve::new(
            ProceduralCurveId::mint("f3d:brep:proc#orphan").unwrap(),
            ProceduralCurveDefinition::Exact { cache: None },
        );
        missing_owner_state.upsert_procedural_curve(
            Some(CurveId::mint("f3d:brep:curve#absent").unwrap()),
            orphan_pc.clone(),
        );
        let mut empty_topo = Topology::default();
        empty_topo.procedural_curves.push(orphan_pc);
        assert!(missing_owner_state
            .run_full_patch_schedule(ctx, &mut empty_topo, &mut unknowns, 0, "")
            .is_err());

        // Direct procedural curve (cache: None) with fit tolerance is rejected on attach.
        let mut direct_fit_state = RetentionAdmissionState::new(Tolerances::default());
        let direct_cid = CurveId::mint("f3d:brep:curve#direct").unwrap();
        let direct_pcid = ProceduralCurveId::mint("f3d:brep:proc#direct").unwrap();
        let direct_curve = Curve {
            id: direct_cid.clone(),
            geometry: CurveGeometry::Procedural {
                construction: direct_pcid.clone(),
                cache: None,
            },
            parameter_range: None,
            source_object: None,
        };
        let fitted_pc = ProceduralCurve::new(
            direct_pcid,
            ProceduralCurveDefinition::Exact {
                cache: Some(LegacyCache::try_new(1.0e-4).unwrap()),
            },
        );
        direct_fit_state.upsert_curve(direct_curve.clone());
        direct_fit_state.upsert_procedural_curve(Some(direct_cid), fitted_pc.clone());
        let mut direct_topo = Topology::default();
        direct_topo.curves.push(direct_curve);
        direct_topo.procedural_curves.push(fitted_pc);
        assert!(direct_fit_state
            .run_full_patch_schedule(ctx, &mut direct_topo, &mut unknowns, 0, "")
            .is_err());
    });
}

#[test]
fn procedural_surface_owner_reassignment_clears_stale_surface_to_proc_surface() {
    let s1_id = SurfaceId::mint("f3d:brep:surface#1").unwrap();
    let s2_id = SurfaceId::mint("f3d:brep:surface#2").unwrap();
    let ps1_id = ProceduralSurfaceId::mint("f3d:brep:proc-surf#1").unwrap();

    let make_plane = |id: &SurfaceId| -> Surface {
        json::from_value(cadmpeg_core::json!({
            "id": id.as_str(),
            "geometry": {
                "kind": "solved",
                "value": {
                    "kind": "plane",
                    "origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                    "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
                    "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0}
                }
            }
        }))
        .unwrap()
    };
    let ps1: ProceduralSurface = json::from_value(cadmpeg_core::json!({
        "id": ps1_id.as_str(),
        "definition": {
            "kind": "offset",
            "support": s2_id.as_str(),
            "distance": 1.0
        }
    }))
    .unwrap();

    let mut state = RetentionAdmissionState::new(Tolerances::default());
    state.upsert_surface(make_plane(&s1_id));
    state.upsert_surface(make_plane(&s2_id));
    state.upsert_procedural_surface(Some(s1_id.clone()), ps1.clone());
    assert_eq!(state.surface_to_proc_surface.get(&s1_id), Some(&ps1_id));

    // Reassign ps1 from s1 to s2 -> s1 must be evicted from surface_to_proc_surface!
    state.upsert_procedural_surface(Some(s2_id.clone()), ps1.clone());
    assert!(
        !state.surface_to_proc_surface.contains_key(&s1_id),
        "stale s1 -> ps1 mapping leaked after owner reassignment"
    );
    assert_eq!(state.surface_to_proc_surface.get(&s2_id), Some(&ps1_id));

    // Detach ps1 via None -> s2 must also be evicted!
    state.upsert_procedural_surface(None, ps1);
    assert!(
        !state.surface_to_proc_surface.contains_key(&s2_id),
        "stale s2 -> ps1 mapping leaked after owner detachment"
    );
}

#[test]
fn duplicate_subset_removal_restores_surviving_subset_shift() {
    let curve_id = CurveId::mint("f3d:brep:curve#dup-sub").unwrap();
    let p1_id = ProceduralCurveId::mint("f3d:brep:proc#sub1").unwrap();
    let p2_id = ProceduralCurveId::mint("f3d:brep:proc#sub2").unwrap();

    let raw_curve = Curve {
        id: curve_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                1,
                vec![-2.0, -2.0, 0.0, 0.0],
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
                None,
                false,
            )
            .unwrap(),
        )),
        parameter_range: Some(IncreasingParameterInterval::new([-2.0, 0.0]).unwrap()),
        source_object: None,
    };
    let sub1 = ProceduralCurve::new(
        p1_id,
        json::from_value(cadmpeg_core::json!({
            "kind": "subset",
            "source": "f3d:brep:curve#base",
            "parameter_range": [0.0, 2.0],
            "sense": false
        }))
        .unwrap(),
    );
    let sub2 = ProceduralCurve::new(
        p2_id.clone(),
        json::from_value(cadmpeg_core::json!({
            "kind": "subset",
            "source": "f3d:brep:curve#base",
            "parameter_range": [0.0, 5.0],
            "sense": false
        }))
        .unwrap(),
    );

    let mut state = RetentionAdmissionState::new(Tolerances::default());
    state.upsert_curve(raw_curve);
    state.upsert_procedural_curve(Some(curve_id.clone()), sub1);
    state.upsert_procedural_curve(Some(curve_id.clone()), sub2);
    // Removing duplicate sub2 MUST restore surviving sub1's shift (+2.0), NOT wipe it!
    state.remove_procedural_curve(&p2_id);
    state.localize_dirty_subsets().unwrap();
    assert_eq!(
        state
            .localized_curve(&curve_id)
            .unwrap()
            .parameter_range
            .unwrap()
            .endpoints(),
        [0.0, 2.0]
    );
}

#[test]
fn attached_subset_curve_upserted_after_subset_proc_does_not_double_link_admits_tracker() {
    let curve_id = CurveId::mint("f3d:brep:curve#attached-sub").unwrap();
    let proc_id = ProceduralCurveId::mint("f3d:brep:proc#attached-sub").unwrap();

    let sub_proc = ProceduralCurve::new(
        proc_id.clone(),
        json::from_value(cadmpeg_core::json!({
            "kind": "subset",
            "source": "f3d:brep:curve#base",
            "parameter_range": [0.0, 2.0],
            "sense": false
        }))
        .unwrap(),
    );
    let nurbs = NurbsCurve::from_lanes(
        1,
        vec![-2.0, -2.0, 0.0, 0.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
        None,
        false,
    )
    .unwrap();
    let attached_curve = Curve {
        id: curve_id.clone(),
        geometry: CurveGeometry::Procedural {
            construction: proc_id.clone(),
            cache: Some(SolvedCurveGeometry::Nurbs(nurbs.clone())),
        },
        parameter_range: Some(IncreasingParameterInterval::new([-2.0, 0.0]).unwrap()),
        source_object: None,
    };

    // Case 1: procedural subset registered BEFORE attached curve is upserted.
    let mut state = RetentionAdmissionState::new(Tolerances::default());
    state.upsert_procedural_curve(Some(curve_id.clone()), sub_proc.clone());
    state.upsert_curve(attached_curve.clone());
    state.localize_dirty_subsets().unwrap();
    assert_eq!(state.admits_tracker().validate(), Ok(()));
    assert_eq!(
        state
            .localized_curve(&curve_id)
            .unwrap()
            .parameter_range
            .unwrap()
            .endpoints(),
        [0.0, 2.0]
    );

    // Case 2: existing Solved curve updated to attached Procedural while subset_shifts holds it.
    let mut state2 = RetentionAdmissionState::new(Tolerances::default());
    let solved_curve = Curve {
        id: curve_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
        parameter_range: Some(IncreasingParameterInterval::new([-2.0, 0.0]).unwrap()),
        source_object: None,
    };
    state2.upsert_curve(solved_curve);
    state2.upsert_procedural_curve(Some(curve_id.clone()), sub_proc);
    state2.upsert_curve(attached_curve);
    state2.localize_dirty_subsets().unwrap();
    assert_eq!(state2.admits_tracker().validate(), Ok(()));
}

#[test]
fn state_mutators_order_and_accessors_round_trip() {
    let mut tracker = AdmitsTracker::default();
    tracker.clear();
    assert_eq!(tracker.validate(), Ok(()));

    let mut state = RetentionAdmissionState::new(Tolerances::default());
    state.set_tolerances(Tolerances::default());
    let edge_id = EdgeId::mint("f3d:brep:edge#e0").unwrap();
    let proc_id = ProceduralCurveId::mint("f3d:brep:construction#c0").unwrap();
    state.set_edge_order(vec![edge_id.clone()]);
    state.set_proc_curve_order(vec![proc_id.clone()]);

    let p0 = PointId::mint("f3d:brep:point#p0").unwrap();
    let v0 = VertexId::mint("f3d:brep:vertex#v0").unwrap();
    let c0 = CurveId::mint("f3d:brep:curve#k0").unwrap();
    let ce0 = CoedgeId::mint("f3d:brep:coedge#ce0").unwrap();
    let s0 = SurfaceId::mint("f3d:brep:surface#s0").unwrap();
    let pc0 = PcurveId::mint("f3d:brep:pcurve#pc0").unwrap();
    let ps0 = ProceduralSurfaceId::mint("f3d:brep:construction#ps0").unwrap();

    let geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry =
        json::from_value(cadmpeg_core::json!({
            "kind": "nurbs",
            "degree": 1,
            "knots": [0.0, 0.0, 1.0, 1.0],
            "periodic": false,
            "poles": {
                "kind": "polynomial",
                "points": [{"u": 0.0, "v": 0.0}, {"u": 1.0, "v": 0.0}]
            }
        }))
        .unwrap();
    let pcurve = Pcurve {
        id: pc0.clone(),
        geometry,
        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
    };
    state.upsert_pcurve(pcurve);
    state.remove_point(&p0);
    state.remove_vertex(&v0);
    state.remove_curve(&c0);
    state.remove_coedge(&ce0);
    state.remove_surface(&s0);
    state.remove_pcurve(&pc0);
    state.remove_procedural_surface(&ps0);
    assert!(state.raw_procedural_curve(&proc_id).is_none());
    assert!(state.edge_projection(&edge_id).is_none());
}
