// SPDX-License-Identifier: Apache-2.0

use crate::xt::emitted::project::*;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::math::Point3;

const INVERSE_FIT_TOLERANCE: f64 = 1e-6;

#[test]
fn numerical_0922b_wide_curve_inverse() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    for d in [[0., 1.], [-1e308, 1e308], [1e308, 1.1e308]] {
        let curve = NurbsCurve::from_lanes(
            1,
            vec![d[0], d[0], d[1], d[1]],
            vec![Point3::new(0., 0., 0.), Point3::new(1., 0., 0.)],
            None,
            false,
        )
        .unwrap();
        let r = nurbs_parameter_at_point(&ctx, &curve, Point3::new(0.3, 0., 0.)).unwrap();
        let result = match r {
            InverseResolution::Unique(p) => Some(p),
            InverseResolution::NoMatch => None,
            InverseResolution::Ambiguous => panic!("ambiguous"),
        };
        println!("SW chart{d:?}: inverse{result:?}");
        let hit = cadmpeg_ir::eval::decode::nurbs_curve_point_at(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &curve,
            result.unwrap(),
        )
        .unwrap();
        assert!((hit.x - 0.3).abs() < INVERSE_FIT_TOLERANCE);
    }
}

use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, FaceId, LoopId, ShellId, SurfaceId, VertexId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Sense,
};

fn sphere_fixture(center: Point3, axis: Vector3, reference: Vector3) -> ProjectedBrep {
    let mut out = ProjectedBrep::default();
    let surface = SurfaceId::mint("test:audit:surface#1").unwrap();
    let curve = CurveId::mint("test:audit:curve#1").unwrap();
    let face = FaceId::mint("test:audit:face#1").unwrap();
    let owner_loop = LoopId::mint("test:audit:loop#1").unwrap();
    let coedge = CoedgeId::mint("test:audit:coedge#1").unwrap();
    let edge = EdgeId::mint("test:audit:edge#1").unwrap();
    let vertex = VertexId::mint("test:audit:vertex#1").unwrap();
    out.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(0., 0., 0.),
                Vector3::new(0., 0., 1.),
                Vector3::new(1., 0., 0.),
                1.,
            )
            .unwrap(),
        )),
    ));
    out.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(center, axis, reference, 1.).unwrap(),
        )),
    ));
    out.faces.push(Face::new(
        face.clone(),
        ShellId::mint("test:audit:shell#1").unwrap(),
        surface,
        Sense::Forward,
        FaceLoops::Unspecified {
            loops: vec![owner_loop.clone()],
        },
    ));
    out.loops.push(Loop {
        id: owner_loop.clone(),
        face,
        boundary: LoopBoundary::Ring(LoopRing::single(coedge.clone())),
    });
    out.coedges.push(Coedge::new(
        coedge.clone(),
        owner_loop,
        edge.clone(),
        coedge,
        Sense::Forward,
    ));
    out.edges.push(Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(vertex.clone(), vertex)),
        ..Edge::new(
            edge,
            EdgeCarrier::new(Some(curve), Some([0., std::f64::consts::TAU])).unwrap(),
        )
    });
    out
}

fn derive_sphere(out: &ProjectedBrep) -> Vec<(Pcurve, Option<[f64; 2]>)> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    derive_spherical_pcurves(
        &ctx,
        BrepArenas::of(out),
        &super::DerivedPassPolicy,
        crate::xt::identity::XtScopeRole::Stream(0),
        "sphere:",
    )
    .expect("spherical pcurve derivation")
    .derived
    .into_iter()
    .map(|(_, pcurve, range)| (pcurve, range))
    .collect()
}

fn error_at(out: &ProjectedBrep, pcurve: &Pcurve, t: f64) -> f64 {
    let uv = cadmpeg_ir::eval::decode::pcurve_uv(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &pcurve.geometry,
        t,
    )
    .unwrap();
    let hit = cadmpeg_ir::eval::decode::surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &out.surfaces[0].geometry,
        uv.u,
        uv.v,
    )
    .unwrap();
    let wanted = cadmpeg_ir::eval::decode::curve_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &out.curves[0].geometry,
        t,
    )
    .unwrap();
    hit.distance(wanted.get())
}

#[test]
fn numerical_0922b_sphere_circle_frames() {
    for (axis, reference, spans) in [
        (Vector3::new(0., 0., 1.), Vector3::new(1., 0., 0.), 1),
        (Vector3::new(0., 0., 1.), Vector3::new(0., 1., 0.), 1),
        (Vector3::new(0., 0., -1.), Vector3::new(1., 0., 0.), 1),
        (Vector3::new(1., 0., 0.), Vector3::new(0., 0., 1.), 2),
    ] {
        let out = sphere_fixture(Point3::new(0., 0., 0.), axis, reference);
        let derived = derive_sphere(&out);
        assert_eq!(derived.len(), spans);
        let residual = error_at(&out, &derived[0].0, 0.3);
        assert!(residual < 32.0 * f64::EPSILON, "{residual}");
    }
}

#[test]
fn a_meridian_through_both_poles_stays_on_the_sphere_chart() {
    let half_pi = std::f64::consts::FRAC_PI_2;
    for reference in [Vector3::new(0., 0., 1.), Vector3::new(0., 1., 0.)] {
        let out = sphere_fixture(Point3::new(0., 0., 0.), Vector3::new(1., 0., 0.), reference);
        let derived = derive_sphere(&out);
        assert!(derived.len() >= 2);
        let mut next = 0.0;
        for (pcurve, range) in &derived {
            let [start, end] = range.expect("span range");
            assert!((start - next).abs() <= 1.0e-12);
            next = end;
            for fraction in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let t = start + (end - start) * fraction;
                let uv = cadmpeg_ir::eval::decode::pcurve_uv(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &pcurve.geometry,
                    t,
                )
                .unwrap();
                assert!(uv.v.abs() <= half_pi + 1.0e-12);
                assert!(error_at(&out, pcurve, t) <= 1.0e-12);
            }
        }
        assert!((next - std::f64::consts::TAU).abs() <= 1.0e-12);
    }
}

#[test]
fn numerical_0922b_sphere_rejects_offset_circle() {
    let out = sphere_fixture(
        Point3::new(10., 0., 0.),
        Vector3::new(0., 0., 1.),
        Vector3::new(1., 0., 0.),
    );
    assert!(derive_sphere(&out).is_empty());
}

#[test]
fn numerical_0922b_large_sphere_equator() {
    let mut out = sphere_fixture(
        Point3::new(0., 0., 0.),
        Vector3::new(0., 0., 1.),
        Vector3::new(1., 0., 0.),
    );
    out.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(
            Point3::new(0., 0., 0.),
            Vector3::new(0., 0., 1.),
            Vector3::new(1., 0., 0.),
            1e200,
        )
        .unwrap(),
    ));
    out.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0., 0., 0.),
            Vector3::new(0., 0., 1.),
            Vector3::new(1., 0., 0.),
            1e200,
        )
        .unwrap(),
    ));
    let derived = derive_sphere(&out);
    assert_eq!(derived.len(), 1);
    assert!(error_at(&out, &derived[0].0, 0.3) / 1e200 < 32.0 * f64::EPSILON);
}

#[test]
fn many_span_inverse_reuse_preserves_the_uncached_result() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut knots = vec![0.0, 0.0];
    knots.extend((1..32).map(f64::from));
    knots.extend([32.0, 32.0]);
    let curve = NurbsCurve::from_lanes(
        1,
        knots,
        (0..=32)
            .map(|i| Point3::new(f64::from(i), 0.0, 0.0))
            .collect(),
        None,
        false,
    )
    .unwrap();
    let _scope = crate::xt::emitted::inverse_cache::Scope::new();
    for target in [Point3::new(12.375, 0.0, 0.0), Point3::new(12.375, 1.0, 0.0)] {
        let expected = nurbs_parameter_at_point_with(&ctx, &curve, target, true).unwrap();
        assert_eq!(
            nurbs_parameter_at_point(&ctx, &curve, target).unwrap(),
            expected
        );
        assert_eq!(
            nurbs_parameter_at_point(&ctx, &curve, target).unwrap(),
            expected
        );
    }
}

fn service_context<T>(run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T) -> T {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    run(&ctx)
}

#[test]
fn a_rational_arc_has_the_range_between_vertices_near_it() {
    let curve = NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ],
        Some(vec![1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0]),
        false,
    )
    .unwrap();
    let off = 1.0 + 1.0e-3;
    let ends = [Point3::new(0.0, off, 0.0), Point3::new(off, 0.0, 0.0)];
    let found = service_context(|ctx| nurbs_vertex_range(ctx, &curve, ends, 1.0e-2)).unwrap();
    let Ok((range, reversed)) = found else {
        panic!("the arc passes both vertices once: {found:?}");
    };
    assert!(reversed);
    assert!(range[0].abs() <= 1.0e-6 && (range[1] - 1.0).abs() <= 1.0e-6);
}

#[test]
fn a_curve_that_passes_a_vertex_twice_in_one_span_states_no_range() {
    // x = t (t - 1) (t + 1) and y = t^2 - 1 cross themselves at the origin,
    // for t = -1 and t = 1, inside the single span [-2, 2].
    let curve = NurbsCurve::from_lanes(
        3,
        vec![-2.0, -2.0, -2.0, -2.0, 2.0, 2.0, 2.0, 2.0],
        vec![
            Point3::new(-6.0, 3.0, 0.0),
            Point3::new(26.0 / 3.0, -7.0 / 3.0, 0.0),
            Point3::new(-26.0 / 3.0, -7.0 / 3.0, 0.0),
            Point3::new(6.0, 3.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap();
    let near = 1.0e-4;
    let ends = |start: Point3| [start, Point3::new(6.0, 3.0, 0.0)];
    service_context(|ctx| {
        let crossing = ends(Point3::new(0.0, 0.0, near));
        assert_eq!(
            nurbs_vertex_range(ctx, &curve, crossing, 1.0e-3).unwrap(),
            Err(crate::xt::issue::UnresolvedRangeReason::VertexPassedMultipleTimes)
        );
        let single = ends(Point3::new(-6.0, 3.0, near));
        assert!(nurbs_vertex_range(ctx, &curve, single, 1.0e-3)
            .unwrap()
            .is_ok());
    });
}

#[test]
fn a_point_close_to_the_end_of_a_span_is_found() {
    let curve = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        None,
        false,
    )
    .unwrap();
    for x in [0.01, 0.99] {
        let found =
            service_context(|ctx| nurbs_parameter_at_point(ctx, &curve, Point3::new(x, 0.0, 0.0)))
                .unwrap();
        let InverseResolution::Unique(parameter) = found else {
            panic!("the point at {x} lies on the curve: {found:?}");
        };
        assert!((parameter - x).abs() <= INVERSE_FIT_TOLERANCE);
    }
}

#[test]
fn vertex_ranges_read_on_forks_are_those_read_in_order() {
    let (curves, jobs): (Vec<_>, Vec<_>) = (0..16_u32)
        .map(|index| {
            let offset = f64::from(index);
            let curve = NurbsCurve::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0],
                vec![
                    Point3::new(offset, 0.0, 0.0),
                    Point3::new(offset + 1.0, 1.0, 0.0),
                    Point3::new(offset + 2.0, 0.0, 0.0),
                    Point3::new(offset + 3.0, 1.0, 0.0),
                ],
                None,
                false,
            )
            .unwrap();
            let mut ends = [
                Point3::new(offset, 0.0, 0.0),
                Point3::new(offset + 3.0, 1.0, 0.0),
            ];
            if index % 2 == 1 {
                ends.reverse();
            }
            (curve, ends)
        })
        .unzip();
    let read = |ctx: &DecodeContext<'_>, slot: usize| {
        nurbs_vertex_range(ctx, &curves[slot], jobs[slot], 1.0e-6)
    };
    let slots: Vec<usize> = (0..jobs.len()).collect();
    let run = |workers: usize| {
        crate::test_support::with_decode_context(|ctx| {
            let (results, trace) = ctx.record_trace(|| {
                let prefix = if workers > 1 {
                    ctx.fork_prefix(workers, &slots, |fork, &slot| read(fork, slot).ok())
                } else {
                    Vec::new()
                };
                slots
                    .iter()
                    .map(|&slot| match prefix.get(slot) {
                        Some(&known) => known,
                        None => read(ctx, slot).unwrap(),
                    })
                    .collect::<Vec<_>>()
            });
            (
                results,
                (trace.additive_charges(), trace.retained_bytes_estimate()),
            )
        })
    };
    let (serial, serial_charges) = run(1);
    let (parallel, parallel_charges) = run(4);
    assert_eq!(parallel, serial);
    assert_eq!(parallel_charges, serial_charges);
    for (slot, found) in serial.into_iter().enumerate() {
        let Ok((range, reversed)) = found else {
            panic!("curve {slot} ends at both vertices: {found:?}");
        };
        assert_eq!(reversed, slot % 2 == 1);
        assert!(range[0].abs() <= 1.0e-6 && (range[1] - 2.0).abs() <= 1.0e-6);
    }
}

#[test]
fn a_vertex_at_the_seam_of_a_closed_curve_states_no_range_and_one_beside_it_does() {
    // The closed square of side 4 starts in the middle of its first side.
    let corners = [
        [0.0, 0.0],
        [2.0, 0.0],
        [2.0, 4.0],
        [-2.0, 4.0],
        [-2.0, 0.0],
        [0.0, 0.0],
    ];
    let curve = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 5.0],
        corners.map(|[x, y]| Point3::new(x, y, 0.0)).to_vec(),
        None,
        false,
    )
    .unwrap();
    let far = Point3::new(0.0, 4.0, 0.0);
    service_context(|ctx| {
        for off in [-1.0e-6, 0.0, 1.0e-6] {
            let ends = [Point3::new(off, 0.0, 0.0), far];
            assert_eq!(
                nurbs_vertex_range(ctx, &curve, ends, 1.0e-3).unwrap(),
                Err(crate::xt::issue::UnresolvedRangeReason::SeamAmbiguous),
                "{off}"
            );
        }
        // The seam is within the allowance of these vertices, and farther
        // from them than the curve is.
        for (off, expected) in [(0.1, [0.05, 2.5]), (-0.1, [2.5, 4.95])] {
            let ends = [Point3::new(off, 0.01, 0.0), far];
            let (range, _) = nurbs_vertex_range(ctx, &curve, ends, 0.5)
                .unwrap()
                .expect("one side of the seam is nearest");
            for (found, expected) in range.into_iter().zip(expected) {
                assert!((found - expected).abs() < 1.0e-6, "{off}: {range:?}");
            }
        }
    });
}
