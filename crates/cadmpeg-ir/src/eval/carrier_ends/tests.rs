// SPDX-License-Identifier: Apache-2.0

use super::{
    edge_pcurve_parameter_ranges, mapped_pcurve_parameter_near_point, pcurve_parameter_ranges,
    pcurve_seeds, PassEvaluator, SurfacePcurveContext,
};
use crate::document::CadIr;
use crate::geometry::nurbs::NurbsSurface;
use crate::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata};
use crate::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use crate::ids::SurfaceId;
use crate::math::{Point2, Point3, Vector3};

fn on_surface<R>(
    surface: SurfaceGeometry,
    search: impl FnOnce(
        &SurfacePcurveContext<'_, '_, &crate::eval::admission::ModelEvaluationPass>,
    ) -> R,
) -> R {
    let surface_id = SurfaceId::mint("test:model:surface#surface").expect("valid identity");
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .push(Surface::new(surface_id.clone(), surface));
    let index = crate::index::ModelIndex::build(&ir);
    let pass = crate::eval::admission::ModelEvaluationPass::new();
    search(&SurfacePcurveContext {
        model: PassEvaluator {
            index: &index,
            pass: &pass,
        },
        surface_id: &surface_id,
        geometry: &ir.geometry.surfaces[0].geometry,
    })
}

fn level_plane(origin: Point3) -> SurfaceGeometry {
    SurfaceGeometry::Solved(crate::test_support::xy_plane_at(origin))
}

#[test]
fn the_allowance_at_a_curve_end_is_the_sum_of_part_10_or_the_floor() {
    let allowance = |linear: f64, tolerances: &[Option<f64>], fit| {
        super::curve_end_allowance(
            crate::scalar::PositiveLength::new(linear).expect("a positive length"),
            tolerances,
            fit,
            &[Point3::new(0.0, -16.0, 0.0), Point3::new(1.0, 2.0, 3.0)],
        )
    };
    let rounding = 2.0_f64.powi(-40);
    let sum = allowance(1.0e-6, &[Some(0.03), None, Some(0.02)], Some(0.04));
    assert!((sum - (0.07 + rounding)).abs() < 1.0e-16);
    assert_eq!(allowance(1.0e-6, &[None, None, None], None), 0.01);
    assert_eq!(allowance(1.0e-6, &[Some(0.004)], Some(0.005)), 0.01);
    let linear = allowance(0.5, &[None, Some(0.1)], None);
    assert!((linear - (0.5 + rounding)).abs() < 1.0e-15);
    assert_eq!(allowance(0.5, &[Some(0.1)], None), 0.5);
}

#[test]
fn raw_nurbs_domain_is_not_treated_as_edge_trim() {
    let pcurve = Pcurve {
        id: "test:model:pcurve#pcurve"
            .try_into()
            .expect("valid identity"),
        geometry: PcurveGeometry::Nurbs {
            nurbs: crate::geometry::pcurve::PcurveNurbs::from_lanes(
                2,
                vec![-1.0, 0.0, 0.0, 1.0, 1.0, 2.0],
                vec![
                    Point2::new(0.0, 0.0),
                    Point2::new(1.0, 0.0),
                    Point2::new(2.0, 0.0),
                ],
                None,
                false,
            )
            .unwrap(),
        },
        metadata: PcurveMetadata::default(),
    };
    assert_eq!(
        pcurve
            .geometry
            .parameter_domain(&cadmpeg_core::decode::test_support::service_decode_context())
            .unwrap()
            .map(crate::scalar::IncreasingParameterInterval::endpoints),
        Some([0.0, 1.0])
    );
    assert!(pcurve_parameter_ranges(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &pcurve,
        None,
        None
    )
    .unwrap()
    .is_none());
}

#[test]
fn untrimmed_cylindrical_pcurve_recovers_an_antipodal_vertex() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        crate::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
        )
        .unwrap(),
    ));
    let surface_id = SurfaceId::mint("test:model:surface#cylinder".to_owned()).unwrap();
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .push(Surface::new(surface_id.clone(), surface.clone()));
    let index = crate::index::ModelIndex::build(&ir);
    let pass = crate::eval::admission::ModelEvaluationPass::new();
    let context = SurfacePcurveContext {
        model: super::PassEvaluator {
            index: &index,
            pass: &pass,
        },
        surface_id: &surface_id,
        geometry: &surface,
    };
    let pcurve = Pcurve {
        id: "test:model:pcurve#semicircle".try_into().unwrap(),
        geometry: PcurveGeometry::Line(
            crate::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, 2.0),
                Point2::new(-std::f64::consts::PI, 0.0),
            )
            .unwrap(),
        ),
        metadata: PcurveMetadata::default(),
    };
    let ranges = edge_pcurve_parameter_ranges(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &context,
        None,
        [Point3::new(3.0, 0.0, 2.0), Point3::new(-3.0, 0.0, 2.0)],
        &pcurve,
        &pcurve,
        1.0e-9,
    )
    .unwrap()
    .expect("one parameter pair reaches both vertices");
    assert!(ranges
        .iter()
        .any(|[start, end]| { start.abs() < 1.0e-9 && (end.abs() - 1.0).abs() < 1.0e-9 }));
}

#[test]
fn line_pcurve_recovers_vertices_from_nurbs_surface_domain_seeds() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            crate::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            crate::geometry::nurbs::NurbsSurfaceAxis::new(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                false,
            ),
            crate::geometry::nurbs::NurbsSurfaceLanes::new(
                vec![
                    vec![
                        Point3::new(0.0, 0.0, 0.0),
                        Point3::new(0.0, 0.0, 0.0),
                        Point3::new(0.0, 0.0, 1.0),
                    ],
                    vec![
                        Point3::new(1.0, 0.0, 0.0),
                        Point3::new(1.0, 0.0, 0.0),
                        Point3::new(1.0, 0.0, 1.0),
                    ],
                ],
                None,
            ),
            false,
        )
        .unwrap(),
    ));
    let pcurve = Pcurve {
        id: "test:model:pcurve#pcurve"
            .try_into()
            .expect("valid identity"),
        geometry: PcurveGeometry::Line(
            crate::geometry::pcurve::LinePcurve::try_new(
                Point2::new(1.0, 0.0),
                Point2::new(0.0, 1.0),
            )
            .unwrap(),
        ),
        metadata: PcurveMetadata::default(),
    };
    on_surface(surface, |context| {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let seeds = pcurve_seeds(&ctx, context, &pcurve).unwrap();
        assert!(seeds.iter().any(|seed| seed.get() == 0.5));

        let ranges = edge_pcurve_parameter_ranges(
            &ctx,
            context,
            None,
            [Point3::new(1.0, 0.0, 0.5625), Point3::new(1.0, 0.0, 0.0625)],
            &pcurve,
            &pcurve,
            1.0e-12,
        )
        .expect("compute the edge pcurve parameter ranges")
        .expect("finite NURBS surface domain should provide recovery seeds");
        assert!(
            ranges.iter().any(|[start, end]| {
                (start - 0.75).abs() <= 1.0e-10 && (end - 0.25).abs() <= 1.0e-10
            }),
            "{ranges:?}"
        );
    });
}

#[test]
fn the_mapped_pcurve_search_halves_a_step_whose_point_overflows() {
    on_surface(level_plane(Point3::new(1.78e308, 0.0, 0.0)), |context| {
        let parabola = PcurveGeometry::Parabola(
            crate::geometry::pcurve::ParabolaPcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(0.0, 1.0),
                0.25,
            )
            .unwrap(),
        );
        let target_parameter = 1.2e153;
        let target = Point3::new(
            1.78e308 + target_parameter * target_parameter,
            target_parameter,
            0.0,
        );
        let seed = crate::scalar::FiniteReal::new(1.0e152).expect("finite seed");
        let parameter = mapped_pcurve_parameter_near_point(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            context,
            &parabola,
            target,
            seed,
            1.0e300,
        )
        .expect("compute the mapped pcurve parameter near point")
        .expect("the halved step reaches the target")
        .get();
        assert!(
            (parameter / target_parameter - 1.0).abs() < 1.0e-6,
            "{parameter}"
        );
    });
}

#[test]
fn the_mapped_pcurve_search_without_a_domain_ends_where_a_step_leaves_the_finite_range() {
    on_surface(level_plane(Point3::new(0.0, 0.0, 0.0)), |context| {
        let line = PcurveGeometry::Line(
            crate::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(0.5, 0.0),
            )
            .unwrap(),
        );
        let seed = crate::scalar::FiniteReal::new(-1.0e308).expect("finite seed");
        assert_eq!(
            mapped_pcurve_parameter_near_point(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                context,
                &line,
                Point3::new(-1.0e308, 0.0, 0.0),
                seed,
                1.0
            )
            .expect("compute the mapped pcurve parameter near point"),
            None
        );
        assert_eq!(
            mapped_pcurve_parameter_near_point(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                context,
                &line,
                Point3::new(-4.0e307, 0.0, 0.0),
                seed,
                1.0
            )
            .expect("compute the mapped pcurve parameter near point")
            .map(crate::scalar::FiniteReal::get),
            Some(-8.0e307)
        );
    });
}

#[test]
fn the_mapped_pcurve_search_accepts_a_matching_seed_whose_pcurve_has_no_tangent() {
    on_surface(level_plane(Point3::new(0.0, 0.0, 0.0)), |context| {
        let offset = |basis| {
            PcurveGeometry::Offset(
                crate::geometry::pcurve::OffsetPcurve::try_new(1.0, Box::new(basis)).unwrap(),
            )
        };
        let pcurve = offset(offset(PcurveGeometry::Line(
            crate::geometry::pcurve::LinePcurve::try_new(
                Point2::new(5.0, 0.0),
                Point2::new(0.0, 1.0),
            )
            .unwrap(),
        )));
        assert!(crate::eval::pcurve_tangent(
            crate::eval::admission::EvaluationAdmission::Standard,
            &pcurve,
            0.5
        )
        .is_err());
        let seed = crate::scalar::FiniteReal::new(0.5).expect("finite seed");
        assert_eq!(
            mapped_pcurve_parameter_near_point(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                context,
                &pcurve,
                Point3::new(3.0, 0.5, 0.0),
                seed,
                0.0
            )
            .expect("compute the mapped pcurve parameter near point"),
            Some(seed)
        );
    });
}

mod inverse_admission;
mod parameter_scaling;

#[test]
fn the_mapped_pcurve_search_finds_the_foot_inside_the_tolerance() {
    on_surface(level_plane(Point3::new(0.0, 0.0, 0.0)), |context| {
        let pcurve = PcurveGeometry::Line(
            crate::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
            )
            .unwrap(),
        );
        let found = mapped_pcurve_parameter_near_point(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            context,
            &pcurve,
            Point3::new(0.5, 0.0, 0.0),
            crate::scalar::FiniteReal::new(0.55).expect("finite seed"),
            0.1,
        )
        .expect("compute the mapped pcurve parameter near point")
        .expect("a parameter within the tolerance");
        assert!((found.get() - 0.5).abs() < 1e-9, "{}", found.get());
    });
}

#[test]
fn a_stale_trim_does_not_bound_the_mapped_pcurve_search() {
    let line = PcurveGeometry::Line(
        crate::geometry::pcurve::LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0))
            .unwrap(),
    );
    let trimmed = PcurveGeometry::Trimmed(
        crate::geometry::pcurve::TrimmedPcurve::from_finite_parts(
            [0.0, 0.5].map(|end| crate::scalar::FiniteReal::new(end).unwrap()),
            true,
            Box::new(line),
        )
        .unwrap(),
    );
    on_surface(level_plane(Point3::new(0.0, 0.0, 0.0)), |context| {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            b"",
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .unwrap();
        let found = mapped_pcurve_parameter_near_point(
            &ctx,
            context,
            &trimmed,
            Point3::new(1.0, 0.0, 0.0),
            crate::scalar::FiniteReal::new(0.25).unwrap(),
            1.0e-9,
        )
        .unwrap();
        assert!(found.is_some_and(|parameter| (parameter.get() - 1.0).abs() < 1.0e-9));
    });
}
