// SPDX-License-Identifier: Apache-2.0

use super::*;

const EPS_PARAMETER: f64 = 1.0e-12;
const EPS_ANGLE: f64 = 1.0e-12;
const EPS_SAME_POINT: f64 = 1.0e-12;

const SMALL_PARAMETER_DOMAIN: f64 = 1e-12;
const INVERSE_FIT_TOLERANCE: f64 = 1e-6;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};

fn bilinear(domain: [f64; 2], scale: f64) -> NurbsSurface {
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![domain[0], domain[0], domain[1], domain[1]], false),
        NurbsSurfaceAxis::new(1, vec![0., 0., 1., 1.], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0., 0., 0.), Point3::new(0., scale, 0.)],
                vec![Point3::new(scale, 0., 0.), Point3::new(scale, scale, 0.)],
            ],
            None,
        ),
        false,
    )
    .unwrap()
}
#[test]
fn numerical_0922_wide_domain_keeps_distinct_roots() {
    let r = unique_inverse_parameter(
        vec![(-5e307, 0.), (5e307, 0.)],
        INVERSE_FIT_TOLERANCE,
        [-1e308, 1e308],
    );
    assert!(matches!(r, InverseResolution::Ambiguous));
}
#[test]
fn numerical_0922_small_domain_keeps_fit_samples() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("test context");
    let mut s = bilinear([0., 1.], 1.);
    s.try_map_control_points(|_, p| {
        let mut p = p.get();
        p.z = p.x * p.y;
        cadmpeg_ir::units::FinitePoint3::new(p).ok_or_else(|| {
            cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                "control_points contains a non-finite point".into(),
            )
        })
    })
    .unwrap();
    for d in [1., SMALL_PARAMETER_DOMAIN] {
        let c = NurbsCurve::from_lanes(
            1,
            vec![0., 0., d, d],
            vec![Point3::new(0., 0., 0.), Point3::new(1., 1., 1.)],
            None,
            false,
        )
        .unwrap();
        let samples = nurbs_curve_sample_parameters(&c, [0., d]).unwrap();
        let (uv, error) = nurbs_degree_one_cache_lanes(&ctx, &s, &c, [0., d])
            .expect("parse the NURBS degree one cache lanes")
            .unwrap();
        let observed = Point3::new(0.5, 0.5, 0.5).distance(
            cadmpeg_ir::eval::decode::nurbs_surface_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &s,
                0.5,
                0.5,
            )
            .unwrap()
            .get(),
        );
        println!(
            "SW d{d:e} samples{samples:?} uv{uv:?} reported_error={error} actual_midpoint_error={observed}"
        );
        assert_eq!(error, observed);
        assert_eq!(samples.len(), 9);
        assert_eq!(samples.first(), Some(&0.0));
        assert_eq!(samples.last(), Some(&d));
    }
}

use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::topology::{EdgeCarrier, FaceLoops, LoopBoundary, LoopRing};
fn sphere_fixture(center: Point3, axis: Vector3, reference: Vector3) -> Brep {
    let mut out = Brep::default();
    let surface = SurfaceId::mint("test:audit:surface#1").unwrap();
    let curve = CurveId::mint("test:audit:curve#1").unwrap();
    let face = FaceId::mint("test:audit:face#1").unwrap();
    let owner_loop = LoopId::mint("test:audit:loop#1").unwrap();
    let coedge = CoedgeId::mint("test:audit:coedge#1").unwrap();
    let edge = EdgeId::mint("test:audit:edge#1").unwrap();
    let vertex = VertexId::mint("test:audit:vertex#1").unwrap();
    out.surfaces.push(Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(0., 0., 0.),
                Vector3::new(0., 0., 1.),
                Vector3::new(1., 0., 0.),
                1.,
            )
            .unwrap(),
        )),
        source_object: None,
    });
    out.curves.push(Curve {
        parameter_range: None,
        id: curve.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(center, axis, reference, 1.).unwrap(),
        )),
        source_object: None,
    });
    out.faces.push(Face {
        non_boundary_wires: Vec::new(),
        id: face.clone(),
        shell: ShellId::mint("test:audit:shell#1").unwrap(),
        surface,
        sense: Sense::Forward,
        loops: FaceLoops::Unspecified {
            loops: vec![owner_loop.clone()],
        },
        name: None,
        color: None,
        tolerance: None,
    });
    out.loops.push(Loop {
        id: owner_loop.clone(),
        face,
        boundary: LoopBoundary::Ring(LoopRing::single(coedge.clone())),
    });
    out.coedges.push(Coedge {
        id: coedge.clone(),
        owner_loop,
        edge: edge.clone(),
        radial_next: coedge,
        sense: Sense::Forward,
        pcurves: vec![],
        use_curve: None,
    });
    out.edges.push(Edge {
        id: edge,
        carrier: EdgeCarrier::new(Some(curve), Some([0., std::f64::consts::TAU])).unwrap(),
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(vertex.clone(), vertex)),
        tolerance: None,
    });
    out
}
fn derive_sphere(out: &mut Brep) {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    derive_spherical_pcurves(&ctx, out, &mut AnnotationBuilder::new())
        .expect("spherical pcurve derivation");
}
fn error_at(out: &Brep, t: f64) -> f64 {
    let uv = cadmpeg_ir::eval::decode::pcurve_uv(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &out.pcurves[0].geometry,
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
        let mut out = sphere_fixture(Point3::new(0., 0., 0.), axis, reference);
        derive_sphere(&mut out);
        assert_eq!(out.pcurves.len(), spans);
        let residual = error_at(&out, 0.3);
        println!(
            "SW circleaxis{axis:?},reference{reference:?},pcurve{:?}:residual{residual}",
            out.pcurves[0].geometry
        );
        assert!(residual < 32.0 * f64::EPSILON);
    }
}
#[test]
fn a_meridian_through_both_poles_stays_on_the_sphere_chart() {
    let half_pi = std::f64::consts::FRAC_PI_2;
    for reference in [Vector3::new(0., 0., 1.), Vector3::new(0., 1., 0.)] {
        let mut out = sphere_fixture(Point3::new(0., 0., 0.), Vector3::new(1., 0., 0.), reference);
        derive_sphere(&mut out);
        let uses = &out.coedges[0].pcurves;
        assert_eq!(uses.len(), out.pcurves.len());
        assert!(uses.len() >= 2);
        let mut next = 0.0;
        for use_ in uses {
            let [start, end] = use_.parameter_range.expect("span range").endpoints();
            assert!((start - next).abs() <= EPS_PARAMETER);
            next = end;
            let pcurve = out
                .pcurves
                .iter()
                .find(|pcurve| pcurve.id == use_.pcurve)
                .expect("span pcurve");
            for fraction in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let t = start + (end - start) * fraction;
                let uv = cadmpeg_ir::eval::decode::pcurve_uv(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &pcurve.geometry,
                    t,
                )
                .unwrap();
                assert!(uv.v.abs() <= half_pi + EPS_ANGLE);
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
                assert!(hit.distance(wanted.get()) <= EPS_SAME_POINT);
            }
        }
        assert!((next - std::f64::consts::TAU).abs() <= EPS_ANGLE);
    }
}
#[test]
fn numerical_0922b_sphere_rejects_offset_circle() {
    let mut out = sphere_fixture(
        Point3::new(10., 0., 0.),
        Vector3::new(0., 0., 1.),
        Vector3::new(1., 0., 0.),
    );
    derive_sphere(&mut out);
    assert!(out.pcurves.is_empty());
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
    derive_sphere(&mut out);
    println!("SW r1e200 equator pcurves{}", out.pcurves.len());
    assert_eq!(out.pcurves.len(), 1);
    assert!(error_at(&out, 0.3) / 1e200 < 32.0 * f64::EPSILON);
}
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
    let _scope = crate::brep::inverse_cache::Scope::new();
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
