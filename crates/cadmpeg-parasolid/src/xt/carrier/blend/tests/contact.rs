// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]
#![allow(clippy::default_trait_access)]

const EPS_TOPOLOGY_TOLERANCE: f64 = 1.0e-8;

use crate::test_support::derived::cyclic_offset_model;
use crate::xt::carrier::blend::{
    blend_contact_offset_matches, closest_pcurve_parameters, closest_spine_parameter,
    constant_surface_offset_between,
};
use crate::xt::carrier::offset::solve_damped_least_squares_4x4;
use crate::xt::carrier::offset::test_support::continue_surface_intersection_parameters;
use cadmpeg_ir::math::Point3;

use cadmpeg_ir::geometry::{
    blends::BlendCrossSection, blends::BlendRadiusLaw, pcurve::PcurveGeometry,
    procedural_curves::ProceduralCurveDefinition, procedural_surfaces::ProceduralSurfaceDefinition,
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Vector3};

fn test_surface(
    u_knots: Vec<f64>,
    _u_count: u32,
    control_points: &[cadmpeg_ir::math::Point3],
    weights: Option<Vec<f64>>,
    u_periodic: bool,
) -> cadmpeg_ir::geometry::nurbs::NurbsSurface {
    cadmpeg_ir::geometry::nurbs::NurbsSurface::from_lanes(
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, u_knots, u_periodic),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
            control_points.chunks(2_usize).map(<[_]>::to_vec).collect(),
            weights.map(|values| values.chunks(2_usize).map(<[_]>::to_vec).collect()),
        ),
        false,
    )
    .unwrap()
}

fn test_pcurve(
    degree: u32,
    knots: Vec<f64>,
    control_points: Vec<Point2>,
    weights: Option<Vec<f64>>,
) -> PcurveGeometry {
    PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            degree,
            knots,
            control_points,
            weights,
            false,
        )
        .unwrap(),
    }
}

#[test]
fn blend_grid_samples_a_wide_finite_spine_domain() {
    use cadmpeg_ir::geometry::{blends::BlendSupport, Curve, ProceduralSurface, Surface};
    use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};

    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = cadmpeg_ir::CadIr::empty();
        let first = SurfaceId::mint("test:model:entity#nx:test:wide-blend-first")
            .expect("identity grammar");
        let second = SurfaceId::mint("test:model:entity#nx:test:wide-blend-second")
            .expect("identity grammar");
        for (id, normal) in [
            (first.clone(), Vector3::new(1.0, 0.0, 0.0)),
            (second.clone(), Vector3::new(0.0, 1.0, 0.0)),
        ] {
            ir.geometry.surfaces.push(Surface {
                id,
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        normal,
                        Vector3::new(0.0, 0.0, 1.0),
                    )
                    .expect("finite support plane"),
                )),
                source_object: None,
            });
        }
        let spine =
            CurveId::mint("test:model:entity#nx:test:wide-blend-spine").expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: spine.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                    1,
                    vec![-f64::MAX, -f64::MAX, f64::MAX, f64::MAX],
                    vec![Point3::new(2.0, 2.0, 0.0), Point3::new(2.0, 2.0, 1.0)],
                    None,
                    false,
                )
                .expect("finite wide spine"),
            )),
            source_object: None,
        });
        let surface = SurfaceId::mint("test:model:entity#nx:test:wide-blend-surface")
            .expect("identity grammar");
        let construction =
            ProceduralSurfaceId::mint("test:model:entity#nx:test:wide-blend-construction")
                .expect("identity grammar");
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
            source_object: None,
        });
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction,
            ProceduralSurfaceDefinition::Blend(
                cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload::try_new(
                    [
                        Some(BlendSupport {
                            surface: first,
                            reversed: false,
                        }),
                        Some(BlendSupport {
                            surface: second,
                            reversed: false,
                        }),
                    ],
                    Some(spine),
                    BlendRadiusLaw::constant(2.0).expect("positive radius"),
                    BlendCrossSection::Circular,
                    cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(None),
                )
                .expect("valid blend"),
            ),
            None,
        ));
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let budget = crate::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
            geometry_ctx,
            crate::xt::carrier::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK,
        );
        let grid = crate::xt::carrier::blend::blend_surface_parameter_grid_with_index_and_budget(
            &index, &surface, 0, &budget,
        )
        .expect("evaluation stays within session limits")
        .expect("finite wide blend grid");
        assert!(grid
            .iter()
            .any(|(uv, point)| uv.u == 0.0 && point.is_finite()));
    });
}

const TEST_SURFACE_INVERSION_WORK: usize = 1_000_000;

#[test]
fn nurbs_parameter_solver_inverts_a_rational_surface_point() {
    let surface = test_surface(
        vec![0.0, 0.0, 1.0, 1.0],
        2,
        &[
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.0, 10.0, 0.0),
            cadmpeg_ir::math::Point3::new(10.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(10.0, 10.0, 0.0),
        ],
        Some(vec![1.0, 2.0, 3.0, 4.0]),
        false,
    );
    let expected = Point2::new(0.37, 0.61);
    let point = cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &surface,
        expected.u,
        expected.v,
    )
    .unwrap();

    let actual = cadmpeg_ir::eval::nurbs_surface_closest_parameter_with_budget(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surface,
        point.get(),
        None,
        &cadmpeg_core::decode::WorkBudget::new(TEST_SURFACE_INVERSION_WORK),
    )
    .expect("find the closest NURBS surface parameters")
    .unwrap();

    assert!((actual.u - expected.u).abs() < 1.0e-10);
    assert!((actual.v - expected.v).abs() < 1.0e-10);

    let after_invalid_seed = cadmpeg_ir::eval::nurbs_surface_closest_parameter_with_budget(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surface,
        point.get(),
        Some(Point2::new(f64::NAN, 0.5)),
        &cadmpeg_core::decode::WorkBudget::new(TEST_SURFACE_INVERSION_WORK),
    )
    .expect("find the closest NURBS surface parameters")
    .unwrap();
    assert!((after_invalid_seed.u - expected.u).abs() < 1.0e-10);
    assert!((after_invalid_seed.v - expected.v).abs() < 1.0e-10);
}

#[test]
fn surface_intersection_continuation_corrects_a_chart_selected_branch() {
    use cadmpeg_ir::geometry::Surface;
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::math::Point3;

    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let first = SurfaceId::mint("test:model:entity#synthetic:first-intersection-plane")
            .expect("identity grammar");
        let second = SurfaceId::mint("test:model:entity#synthetic:second-intersection-plane")
            .expect("identity grammar");
        ir.geometry.surfaces.extend([
            Surface {
                id: first.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
            Surface {
                id: second.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 1.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
        ]);
        let chart = vec![
            Point3::new(1.0e-4, -2.0e-4, 0.0),
            Point3::new(-1.0e-4, 2.0e-4, 2.0),
            Point3::new(2.0e-4, 1.0e-4, 5.0),
        ];
        let lanes = continue_surface_intersection_parameters(
            geometry_ctx,
            &ir,
            [&first, &second],
            &chart,
            1.0e-3,
        )
        .unwrap();
        assert_eq!(lanes[0].len(), chart.len());
        for (ordinal, expected_z) in [0.0, 2.0, 5.0].into_iter().enumerate() {
            let first_point = cadmpeg_ir::eval::model_surface_point_by_id(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &cadmpeg_ir::index::ModelIndex::build(&ir),
                &first,
                lanes[0][ordinal].u,
                lanes[0][ordinal].v,
            )
            .unwrap();
            let second_point = cadmpeg_ir::eval::model_surface_point_by_id(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &cadmpeg_ir::index::ModelIndex::build(&ir),
                &second,
                lanes[1][ordinal].u,
                lanes[1][ordinal].v,
            )
            .unwrap();
            assert!((first_point.x - second_point.x).abs() < 1.0e-10);
            assert!((first_point.y - second_point.y).abs() < 1.0e-10);
            assert!((first_point.z - second_point.z).abs() < 1.0e-10);
            assert!((first_point.z - expected_z).abs() < 1.0e-10);
        }

        let off_branch = [chart[0], Point3::new(1.0, 1.0, 2.0)];
        assert!(continue_surface_intersection_parameters(
            geometry_ctx,
            &ir,
            [&first, &second],
            &off_branch,
            1.0e-3,
        )
        .is_none());
        assert!(continue_surface_intersection_parameters(
            geometry_ctx,
            &ir,
            [&first, &first],
            &chart,
            1.0e-3,
        )
        .is_none());

        let cylinder = SurfaceId::mint("test:model:entity#synthetic:intersection-cylinder")
            .expect("identity grammar");
        let section_plane =
            SurfaceId::mint("test:model:entity#synthetic:intersection-section-plane")
                .expect("identity grammar");
        ir.geometry.surfaces.extend([
            Surface {
                id: cylinder.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                    cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        2.0,
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
            Surface {
                id: section_plane.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
        ]);
        let circular_chart = [0.0_f64, 0.3, 0.8]
            .map(|angle| Point3::new(2.0 * angle.cos(), 2.0 * angle.sin(), 1.0e-5));
        let circular_lanes = continue_surface_intersection_parameters(
            geometry_ctx,
            &ir,
            [&cylinder, &section_plane],
            &circular_chart,
            1.0e-3,
        )
        .unwrap();
        for (cylinder_uv, plane_uv) in circular_lanes[0].iter().zip(&circular_lanes[1]) {
            let cylinder_point = cadmpeg_ir::eval::model_surface_point_by_id(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &cadmpeg_ir::index::ModelIndex::build(&ir),
                &cylinder,
                cylinder_uv.u,
                cylinder_uv.v,
            )
            .unwrap();
            let plane_point = cadmpeg_ir::eval::model_surface_point_by_id(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &cadmpeg_ir::index::ModelIndex::build(&ir),
                &section_plane,
                plane_uv.u,
                plane_uv.v,
            )
            .unwrap();
            assert!((cylinder_point.x - plane_point.x).abs() < 1.0e-8);
            assert!((cylinder_point.y - plane_point.y).abs() < 1.0e-8);
            assert!((cylinder_point.z - plane_point.z).abs() < 1.0e-8);
        }

        let tangent_cylinder = SurfaceId::mint("test:model:entity#synthetic:tangent-cylinder")
            .expect("identity grammar");
        let tangent_plane =
            SurfaceId::mint("test:model:entity#synthetic:tangent-plane").expect("identity grammar");
        ir.geometry.surfaces.extend([
            Surface {
                id: tangent_cylinder.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                    cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                        Point3::new(0.0, 0.0, 1.0),
                        Vector3::new(0.0, 1.0, 0.0),
                        Vector3::new(0.0, 0.0, -1.0),
                        1.0,
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
            Surface {
                id: tangent_plane.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
        ]);
        let tangent_chart = [0.0, 1.0, 3.0, 6.0].map(|y| Point3::new(0.0, y, 0.0));
        let tangent_lanes = continue_surface_intersection_parameters(
            geometry_ctx,
            &ir,
            [&tangent_cylinder, &tangent_plane],
            &tangent_chart,
            1.0e-8,
        )
        .unwrap();
        for (ordinal, y) in [0.0, 1.0, 3.0, 6.0].into_iter().enumerate() {
            assert!((tangent_lanes[0][ordinal].v - y).abs() < 1.0e-10);
            assert!((tangent_lanes[1][ordinal].v - y).abs() < 1.0e-10);
        }

        let seam_chart = [3.0_f64, 3.1, 3.2, 3.3]
            .map(|angle| Point3::new(2.0 * angle.cos(), 2.0 * angle.sin(), 1.0e-5));
        let seam_lanes = continue_surface_intersection_parameters(
            geometry_ctx,
            &ir,
            [&cylinder, &section_plane],
            &seam_chart,
            1.0e-3,
        )
        .unwrap();
        assert!(seam_lanes[0].windows(2).all(|pair| pair[0].u < pair[1].u));
        assert!(seam_lanes[0].last().unwrap().u > std::f64::consts::PI);

        let periodic_nurbs = SurfaceId::mint("test:model:entity#synthetic:periodic-nurbs-prism")
            .expect("identity grammar");
        let nurbs_section = SurfaceId::mint("test:model:entity#synthetic:periodic-nurbs-section")
            .expect("identity grammar");
        let periodic_geometry = test_surface(
            vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
            5,
            [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (1.0, 0.0)]
                .into_iter()
                .flat_map(|(x, y)| [Point3::new(x, y, 0.0), Point3::new(x, y, 1.0)])
                .collect::<Vec<_>>()
                .as_slice(),
            None,
            true,
        );
        ir.geometry.surfaces.extend([
            Surface {
                id: periodic_nurbs.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                    periodic_geometry.clone(),
                )),
                source_object: None,
            },
            Surface {
                id: nurbs_section.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.5),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
        ]);
        let nurbs_chart = [3.8, 3.9, 4.1, 4.2].map(|u| {
            cadmpeg_ir::eval::decode::nurbs_surface_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &periodic_geometry,
                u,
                0.5,
            )
            .unwrap()
            .get()
        });
        let nurbs_lanes = continue_surface_intersection_parameters(
            geometry_ctx,
            &ir,
            [&periodic_nurbs, &nurbs_section],
            &nurbs_chart,
            1.0e-8,
        )
        .unwrap();
        assert!(nurbs_lanes[0].windows(2).all(|pair| pair[0].u < pair[1].u));
        assert!(nurbs_lanes[0].last().unwrap().u > 4.0);
    });
}

#[test]
fn surface_intersection_jacobian_is_stable_at_large_model_coordinates() {
    use cadmpeg_ir::geometry::Surface;
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::math::Point3;

    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let horizontal = SurfaceId::mint("test:model:entity#synthetic:large-horizontal-plane")
            .expect("identity grammar");
        let vertical = SurfaceId::mint("test:model:entity#synthetic:large-vertical-plane")
            .expect("identity grammar");
        let origin = Point3::new(1.0e16, 1.0e16, 0.0);
        ir.geometry.surfaces.extend([
            Surface {
                id: horizontal.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        origin,
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
            Surface {
                id: vertical.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        origin,
                        Vector3::new(0.0, 1.0, 0.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
        ]);
        let chart =
            [0.0, 4.0, 8.0].map(|distance| Point3::new(origin.x + distance, origin.y, origin.z));

        let lanes = continue_surface_intersection_parameters(
            geometry_ctx,
            &ir,
            [&horizontal, &vertical],
            &chart,
            0.1,
        )
        .expect("exact plane partials keep the continuation Jacobian full rank");

        for (ordinal, expected) in [0.0, 4.0, 8.0].into_iter().enumerate() {
            assert_eq!(lanes[0][ordinal], Point2::new(expected, 0.0));
            assert_eq!(lanes[1][ordinal], Point2::new(expected, 0.0));
        }
    });
}

#[test]
fn damped_intersection_correction_reduces_a_rank_deficient_system() {
    let matrix = [
        [1.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, -1.0],
        [0.0, 0.0, 0.0, 0.0],
        [1.0, 0.0, 1.0, 0.0],
    ];
    let rhs = [2.0, -4.0, 0.0, 6.0];

    let step = solve_damped_least_squares_4x4(matrix, rhs).unwrap();
    let residual = std::array::from_fn::<_, 4, _>(|row| {
        (0..4)
            .map(|column| matrix[row][column] * step[column])
            .sum::<f64>()
            - rhs[row]
    });

    assert!(residual.iter().all(|value| value.abs() < 1.0e-8));
    assert!(step.iter().all(|value| value.is_finite()));
    for (actual, expected) in step.into_iter().zip([4.0, -2.0, 2.0, 2.0]) {
        assert!((actual - expected).abs() < 1.0e-8);
    }
}

#[test]
fn periodic_surface_lookup_rejects_a_cyclic_offset_graph() {
    let (ir, surfaces) = cyclic_offset_model(1.0);

    let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    assert_eq!(
        crate::xt::carrier::offset::surface_parameter_periods_with_index(
            &model_index,
            &surfaces[0]
        ),
        [None, None]
    );
}

/// The surface of the degree-one profile through the `(x, z)` points of
/// `profile`, extruded to `y = 10`.
fn extruded_profile(
    profile: [(f64, f64); 5],
    u_knots: Vec<f64>,
    weights: Option<Vec<f64>>,
) -> cadmpeg_ir::geometry::nurbs::NurbsSurface {
    let control_points: Vec<_> = profile
        .into_iter()
        .flat_map(|(x, z)| {
            [
                cadmpeg_ir::math::Point3::new(x, 0.0, z),
                cadmpeg_ir::math::Point3::new(x, 10.0, z),
            ]
        })
        .collect();
    test_surface(u_knots, 5, &control_points, weights, false)
}

/// The closest-parameter search for the surface point at `expected` returns
/// `expected` from `seed`.
#[track_caller]
fn assert_closest_parameter(
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    expected: Point2,
    seed: Point2,
) {
    let point = cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        surface,
        expected.u,
        expected.v,
    )
    .unwrap();

    let actual = cadmpeg_ir::eval::nurbs_surface_closest_parameter_with_budget(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        surface,
        point.get(),
        Some(seed),
        &cadmpeg_core::decode::WorkBudget::new(TEST_SURFACE_INVERSION_WORK),
    )
    .expect("find the closest NURBS surface parameters")
    .unwrap();

    assert!((actual.u - expected.u).abs() < 1.0e-10);
    assert!((actual.v - expected.v).abs() < 1.0e-10);
}

#[test]
fn nurbs_parameter_solver_rejects_a_remote_local_minimum_seed() {
    let surface = extruded_profile(
        [
            (-10.0, 0.0),
            (0.0, 0.0),
            (10.0, 2.0),
            (0.0, 4.0),
            (-10.0, 4.0),
        ],
        vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0],
        None,
    );
    assert_closest_parameter(&surface, Point2::new(0.125, 0.3), Point2::new(0.875, 0.3));
}

#[test]
fn nurbs_parameter_solver_preserves_close_equal_branches() {
    let surface = extruded_profile(
        [(-1.0, 0.0), (0.0, 0.0), (1.0, 1.0), (0.0, 0.0), (-1.0, 2.0)],
        vec![0.0, 0.0, 0.4999, 0.5, 0.5001, 1.0, 1.0],
        Some(vec![1.0, 1.2, 1.0, 1.2, 1.0, 1.2, 1.0, 1.2, 1.0, 1.2]),
    );
    assert_closest_parameter(
        &surface,
        Point2::new(0.5001, 0.3),
        Point2::new(0.50011, 0.3),
    );
}

#[test]
fn nurbs_curve_closest_parameter_does_not_trust_a_remote_seed() {
    use cadmpeg_ir::geometry::{nurbs::NurbsCurve, Curve};
    use cadmpeg_ir::ids::CurveId;

    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let curve =
            CurveId::mint("test:model:entity#synthetic:piecewise-spine").expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    1,
                    vec![0.0, 0.0, 0.5, 1.0, 1.0],
                    vec![
                        cadmpeg_ir::math::Point3::new(-10.0, 0.0, 0.0),
                        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                        cadmpeg_ir::math::Point3::new(10.0, 10.0, 0.0),
                    ],
                    None,
                    false,
                )
                .unwrap(),
            )),
            source_object: None,
        });

        let actual = closest_spine_parameter(
            geometry_ctx,
            &ir,
            &curve,
            cadmpeg_ir::math::Point3::new(-5.0, 2.0, 0.0),
            Some(0.9),
        )
        .unwrap();

        assert!((actual - 0.25).abs() < 1.0e-10);
    });
}

#[test]
fn spine_contact_pcurve_inverts_linear_and_rational_support_parameters() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let pcurve = test_pcurve(
            1,
            vec![2.0, 2.0, 5.0, 9.0, 9.0],
            vec![
                Point2::new(-1.0, 3.0),
                Point2::new(2.0, 6.0),
                Point2::new(6.0, 4.0),
            ],
            None,
        );

        let first = closest_pcurve_parameters(geometry_ctx, &pcurve, Point2::new(0.5, 4.5), None)
            .unwrap()
            .unwrap()[0];
        let second = closest_pcurve_parameters(geometry_ctx, &pcurve, Point2::new(5.0, 4.5), None)
            .unwrap()
            .unwrap()[0];

        assert!((first - 3.5).abs() < 1.0e-12);
        assert!((second - 8.0).abs() < 1.0e-12);

        let rational = test_pcurve(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
            Some(vec![1.0, 2.0]),
        );
        let rational_parameter =
            closest_pcurve_parameters(geometry_ctx, &rational, Point2::new(0.5, 0.0), None)
                .unwrap()
                .unwrap()[0];
        assert!((rational_parameter - 1.0 / 3.0).abs() < 1.0e-10);

        let quadratic = test_pcurve(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 1.0),
                Point2::new(2.0, 0.0),
            ],
            None,
        );
        let quadratic_parameter =
            closest_pcurve_parameters(geometry_ctx, &quadratic, Point2::new(1.0, 0.5), None)
                .unwrap()
                .unwrap()[0];
        assert!((quadratic_parameter - 0.5).abs() < 1.0e-10);

        let folded = test_pcurve(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 2.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(0.0, 0.0),
            ],
            None,
        );
        let first_fold =
            closest_pcurve_parameters(geometry_ctx, &folded, Point2::new(0.0, 0.0), Some(0.1))
                .unwrap()
                .unwrap()[0];
        let second_fold =
            closest_pcurve_parameters(geometry_ctx, &folded, Point2::new(0.0, 0.0), Some(1.9))
                .unwrap()
                .unwrap()[0];
        assert_eq!(first_fold, 0.0);
        assert_eq!(second_fold, 2.0);
        assert_eq!(
            closest_pcurve_parameters(geometry_ctx, &folded, Point2::new(0.0, 0.0), Some(0.1))
                .unwrap()
                .unwrap(),
            [0.0, 2.0]
        );
        assert_eq!(
            closest_pcurve_parameters(geometry_ctx, &folded, Point2::new(0.0, 0.0), Some(1.9))
                .unwrap()
                .unwrap(),
            [2.0, 0.0]
        );

        let mut rational_folded = folded.clone();
        let PcurveGeometry::Nurbs { nurbs } = &mut rational_folded else {
            panic!("folded test pcurve is NURBS");
        };
        *nurbs = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            nurbs.degree(),
            nurbs.knots().to_vec(),
            nurbs.pole_rows().raw_points(),
            Some([1.0; 3].to_vec()),
            nurbs.periodic(),
        )
        .unwrap();
        assert_eq!(
            closest_pcurve_parameters(
                geometry_ctx,
                &rational_folded,
                Point2::new(0.0, 0.0),
                Some(0.1),
            )
            .unwrap()
            .unwrap(),
            [0.0, 2.0]
        );
        assert_eq!(
            closest_pcurve_parameters(
                geometry_ctx,
                &rational_folded,
                Point2::new(0.0, 0.0),
                Some(1.9),
            )
            .unwrap()
            .unwrap(),
            [2.0, 0.0]
        );

        let quadratic_folded = test_pcurve(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(0.0, 0.0),
            ],
            None,
        );
        assert_eq!(
            closest_pcurve_parameters(
                geometry_ctx,
                &quadratic_folded,
                Point2::new(0.0, 0.0),
                Some(0.1),
            )
            .unwrap()
            .unwrap(),
            [0.0, 1.0]
        );
        assert_eq!(
            closest_pcurve_parameters(
                geometry_ctx,
                &quadratic_folded,
                Point2::new(0.0, 0.0),
                Some(0.9),
            )
            .unwrap()
            .unwrap(),
            [1.0, 0.0]
        );
    });
}

#[test]
fn blend_contact_offset_requires_the_radius_magnitude() {
    assert!(blend_contact_offset_matches(2.0, 5.0, 3.0));
    assert!(blend_contact_offset_matches(2.0, -1.0, 3.0));
    assert!(blend_contact_offset_matches(
        2.0,
        f64::from_bits(5.0f64.to_bits() + 1),
        3.0,
    ));
    assert!(!blend_contact_offset_matches(2.0, 5.001, 3.0));
}

#[test]
fn blend_contact_matches_separate_analytic_offset_carriers() {
    use cadmpeg_ir::geometry::Surface;
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::math::Point3;

    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let support =
        SurfaceId::mint("test:model:entity#synthetic:support-cylinder").expect("identity grammar");
    let offset =
        SurfaceId::mint("test:model:entity#synthetic:offset-cylinder").expect("identity grammar");
    let cylinder = |id, radius| Surface {
        id,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(-46.75, 0.0, -112.06),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, -1.0),
                radius,
            )
            .unwrap(),
        )),
        source_object: None,
    };
    ir.geometry.surfaces.extend([
        cylinder(support.clone(), 294.0),
        cylinder(offset.clone(), 299.0),
    ]);

    assert_eq!(
        constant_surface_offset_between(&ir, &support, &offset, 0),
        Some(5.0)
    );
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) =
        &mut ir.geometry.surfaces[1].geometry
    else {
        panic!("unexpected branch")
    };
    let origin = cylinder_surface.origin();
    let axis = cylinder_surface.frame().axis().as_raw();
    let ref_direction = cylinder_surface.frame().reference().as_raw();
    let radius = cylinder_surface.radius().get();
    let mut origin = *origin;
    origin.y = 1.0;
    *cylinder_surface = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
        origin,
        *axis,
        *ref_direction,
        radius,
    )
    .unwrap();
    assert!(constant_surface_offset_between(&ir, &support, &offset, 0).is_none());

    let support_plane =
        SurfaceId::mint("test:model:entity#synthetic:support-plane").expect("identity grammar");
    let offset_plane =
        SurfaceId::mint("test:model:entity#synthetic:offset-plane").expect("identity grammar");
    let plane = |id, origin| Surface {
        id,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                origin,
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
    };
    ir.geometry.surfaces.extend([
        plane(support_plane.clone(), Point3::new(10.0, 20.0, 30.0)),
        plane(offset_plane.clone(), Point3::new(10.0, 20.0, 35.0)),
    ]);
    assert_eq!(
        constant_surface_offset_between(&ir, &support_plane, &offset_plane, 0),
        Some(5.0)
    );
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) =
        &mut ir.geometry.surfaces[3].geometry
    else {
        panic!("unexpected branch")
    };
    let origin = plane_surface.origin();
    let normal = plane_surface.frame().axis().as_raw();
    let u_axis = plane_surface.frame().reference().as_raw();
    let mut origin = *origin;
    origin.x += 1.0;
    *plane_surface =
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin, *normal, *u_axis).unwrap();
    assert!(constant_surface_offset_between(&ir, &support_plane, &offset_plane, 0).is_none());
}

#[test]
fn torus_offset_distance_follows_the_oriented_normal() {
    use cadmpeg_ir::geometry::{analytic::TorusSurface, Surface};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::scalar::{NonZeroLength, PositiveLength};
    use cadmpeg_ir::units::{FinitePoint3, OrthonormalFrame3};

    let support = SurfaceId::mint("test:model:entity#synthetic:support-torus").unwrap();
    let offset = SurfaceId::mint("test:model:entity#synthetic:offset-torus").unwrap();
    let torus = |id: &SurfaceId, radius, reversed| Surface {
        id: id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            TorusSurface::with_parameter_frame_reversed(
                FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).unwrap(),
                OrthonormalFrame3::new(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0))
                    .unwrap(),
                PositiveLength::new(20.0).unwrap(),
                NonZeroLength::new(radius).unwrap(),
                reversed,
            ),
        )),
        source_object: None,
    };
    for (radius, reversed) in [(5.0, false), (5.0, true), (-5.0, false), (-5.0, true)] {
        let source = torus(&support, radius, reversed);
        let moved = source
            .geometry
            .solved()
            .and_then(|solved| solved.analytic_offset(1.5))
            .unwrap();
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        ir.geometry.surfaces.extend([
            source,
            Surface {
                id: offset.clone(),
                geometry: SurfaceGeometry::Solved(moved),
                source_object: None,
            },
        ]);
        assert_eq!(
            constant_surface_offset_between(&ir, &support, &offset, 0),
            Some(1.5),
            "{radius} {reversed}"
        );
        ir.geometry.surfaces[1] = torus(&offset, radius, !reversed);
        assert_eq!(
            constant_surface_offset_between(&ir, &support, &offset, 0),
            None
        );
    }
}

#[test]
fn blend_contact_matches_concentric_blend_carriers() {
    use cadmpeg_ir::geometry::{blends::BlendSupport, ProceduralSurface, Surface};
    use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::math::Point3;

    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let first = SurfaceId::mint("test:model:entity#synthetic:first").expect("identity grammar");
    let second = SurfaceId::mint("test:model:entity#synthetic:second").expect("identity grammar");
    let first_offset =
        SurfaceId::mint("test:model:entity#synthetic:first-offset").expect("identity grammar");
    let second_offset =
        SurfaceId::mint("test:model:entity#synthetic:second-offset").expect("identity grammar");
    let plane = |id, origin, normal, u_axis| Surface {
        id,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin, normal, u_axis).unwrap(),
        )),
        source_object: None,
    };
    ir.geometry.surfaces.extend([
        plane(
            first.clone(),
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ),
        plane(
            second.clone(),
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ),
        plane(
            first_offset.clone(),
            Point3::new(3.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ),
        plane(
            second_offset.clone(),
            Point3::new(0.0, 3.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ),
    ]);

    let spine =
        CurveId::mint("test:model:entity#synthetic:shared-spine").expect("identity grammar");
    let inner =
        SurfaceId::mint("test:model:entity#synthetic:inner-blend").expect("identity grammar");
    let outer =
        SurfaceId::mint("test:model:entity#synthetic:outer-blend").expect("identity grammar");
    for (surface, supports, radius) in [
        (inner.clone(), [first, second], 0.7),
        (outer.clone(), [first_offset, second_offset], 3.7),
    ] {
        let construction =
            ProceduralSurfaceId::mint(format!("{surface}:construction")).expect("identity grammar");
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
            source_object: None,
        });
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction,
            ProceduralSurfaceDefinition::Blend(
                cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload::try_new(
                    supports.map(|surface| {
                        Some(BlendSupport {
                            surface,
                            reversed: false,
                        })
                    }),
                    Some(spine.clone()),
                    BlendRadiusLaw::constant(radius).unwrap(),
                    BlendCrossSection::Circular,
                    cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(None),
                )
                .unwrap(),
            ),
            None,
        ));
    }

    assert_eq!(
        constant_surface_offset_between(&ir, &inner, &outer, 0),
        Some(3.0)
    );
    let outer_definition = ir
        .geometry
        .procedural_surfaces
        .iter_mut()
        .find(|candidate| {
            candidate.id
                == ProceduralSurfaceId::mint("test:model:entity#synthetic:outer-blend:construction")
                    .expect("identity grammar")
        })
        .unwrap();
    outer_definition.edit_definition(|definition| {
        let ProceduralSurfaceDefinition::Blend(definition_payload) = definition else {
            panic!("unexpected branch")
        };
        let mut edited_supports = definition_payload.supports().clone();
        let supports = &mut edited_supports;

        supports[0].as_mut().unwrap().reversed = true;
        *definition_payload = cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload::try_new(
            edited_supports,
            definition_payload.spine().clone(),
            definition_payload.radius().clone(),
            definition_payload.cross_section().clone(),
            cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(
                definition_payload
                    .native()
                    .map(cadmpeg_ir::geometry::blends::RollingBallConstruction::to_raw)
                    .map(Box::new),
            ),
        )
        .unwrap();
    });
    assert!(constant_surface_offset_between(&ir, &inner, &outer, 0).is_none());
}

#[test]
fn reverse_blend_contact_transfers_a_boundary_sample_to_its_support() {
    use cadmpeg_ir::geometry::{
        blends::BlendSupport, intersection_curves::IntcurveSupportContext,
        intersection_curves::IntcurveSupportSide, Curve, ProceduralCurve, ProceduralSurface,
        Surface,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::math::Point3;

    const FIT_TOLERANCE: f64 = 1.0e-10;

    crate::test_support::with_decode_context(|geometry_ctx| {
        let support = SurfaceId::mint("test:model:entity#synthetic:reverse-contact-support")
            .expect("identity grammar");
        let support_offset =
            SurfaceId::mint("test:model:entity#synthetic:reverse-contact-support-offset")
                .expect("identity grammar");
        let other = SurfaceId::mint("test:model:entity#synthetic:reverse-contact-other")
            .expect("identity grammar");
        let blend = SurfaceId::mint("test:model:entity#synthetic:reverse-contact-blend")
            .expect("identity grammar");
        let spine = CurveId::mint("test:model:entity#synthetic:reverse-contact-spine")
            .expect("identity grammar");
        let spine_procedural =
            ProceduralCurveId::mint("test:model:entity#synthetic:reverse-contact-spine-record")
                .expect("identity grammar");
        let support_offset_construction = ProceduralSurfaceId::mint(
            "test:model:entity#synthetic:reverse-contact-support-offset-record",
        )
        .expect("identity grammar");
        let blend_construction =
            ProceduralSurfaceId::mint("test:model:entity#synthetic:reverse-contact-blend-record")
                .expect("identity grammar");
        let plane = |id, origin, normal| Surface {
            id,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    origin,
                    normal,
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            )),
            source_object: None,
        };
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        ir.geometry.surfaces.extend([
            plane(
                support.clone(),
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            ),
            plane(
                support_offset.clone(),
                Point3::new(1.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            ),
            plane(
                other.clone(),
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
            ),
            Surface {
                id: blend.clone(),
                geometry: SurfaceGeometry::Procedural {
                    construction: blend_construction.clone(),
                    cache: None,
                },
                source_object: None,
            },
        ]);
        let _attached = ir.geometry.add_procedural_surface(
            &support_offset,
            ProceduralSurface::new(
                support_offset_construction.clone(),
                ProceduralSurfaceDefinition::Offset(
                    cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                        support.clone(),
                        cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
                    ),
                ),
                None,
            ),
        );
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            blend_construction,
            ProceduralSurfaceDefinition::Blend(
                cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload::try_new(
                    [
                        Some(BlendSupport {
                            surface: support.clone(),
                            reversed: false,
                        }),
                        Some(BlendSupport {
                            surface: other.clone(),
                            reversed: false,
                        }),
                    ],
                    Some(spine.clone()),
                    BlendRadiusLaw::constant(1.0).unwrap(),
                    BlendCrossSection::Circular,
                    cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(None),
                )
                .unwrap(),
            ),
            None,
        ));
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: spine.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            )),
            source_object: None,
        });
        let contact_pcurve = test_pcurve(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
            None,
        );
        let _attached = ir.geometry.add_procedural_curve(
            &spine,
            ProceduralCurve::new(
                spine_procedural,
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::try_new(
                        [
                            IntcurveSupportSide {
                                surface: Some(support_offset),
                                pcurve: Some(contact_pcurve.clone().into()),
                            },
                            IntcurveSupportSide {
                                surface: Some(other),
                                pcurve: Some(contact_pcurve.into()),
                            },
                        ],
                        [0.0, 1.0],
                        [Vec::new(), Vec::new(), Vec::new()],
                    )
                    .unwrap(),
                    asm: None,
                    cache: None,
                },
            ),
        );

        let source_pcurve = test_pcurve(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            [Point2::new(0.0, 1.0), Point2::new(1.0, 1.0)].to_vec(),
            None,
        );
        let parameter = 0.35;
        let expected = Point2::new(parameter, 0.0);
        let point = Point3::new(0.0, 0.0, parameter);
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let geometry_budget = crate::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
            geometry_ctx,
            crate::xt::carrier::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK,
        );
        let mut contact_seeds = crate::xt::carrier::blend::BlendContactSeedCache::default();
        let actual = crate::xt::carrier::blend::blend_support_parameter_from_source_pcurve(
            &index,
            &crate::xt::carrier::blend::SourcePcurveSample {
                blend: &blend,
                support: &support,
                source_pcurve: &source_pcurve,
                curve_parameter: parameter,
            },
            crate::xt::carrier::blend::BoundaryInverseTarget {
                point,
                seed: None,
                tolerance: FIT_TOLERANCE,
            },
            &mut contact_seeds,
            &geometry_budget,
        )
        .expect("evaluation stays within session limits")
        .expect("reverse contact relation transfers the certified boundary");
        assert!((actual.u - expected.u).abs() <= FIT_TOLERANCE);
        assert!((actual.v - expected.v).abs() <= FIT_TOLERANCE);
    });
}

#[test]
fn closest_spine_parameter_inverts_periodic_analytic_curves() {
    use cadmpeg_ir::geometry::Curve;
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::math::Point3;

    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let ellipse =
            CurveId::mint("test:model:entity#synthetic:ellipse-spine").expect("identity grammar");
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
            cadmpeg_ir::geometry::analytic::EllipseCurve::try_new(
                Point3::new(2.0, 3.0, 4.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                12.0,
                5.0,
            )
            .unwrap(),
        ));
        let parameter = 1.2;
        let mut point = cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &geometry,
            parameter,
        )
        .unwrap()
        .get();
        point.y += 3.0;
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: ellipse.clone(),
            geometry,
            source_object: None,
        });

        let first = closest_spine_parameter(geometry_ctx, &ir, &ellipse, point, None).unwrap();
        let continued = closest_spine_parameter(
            geometry_ctx,
            &ir,
            &ellipse,
            point,
            Some(parameter + std::f64::consts::TAU),
        )
        .unwrap();

        assert!((first - parameter).abs() < 1.0e-8, "{first}");
        assert!(
            (continued - parameter - std::f64::consts::TAU).abs() < 1.0e-8,
            "{continued}"
        );

        let center = Point3::new(2.0, 3.0, 4.0);
        let upper =
            closest_spine_parameter(geometry_ctx, &ir, &ellipse, center, Some(1.4)).unwrap();
        let lower =
            closest_spine_parameter(geometry_ctx, &ir, &ellipse, center, Some(4.8)).unwrap();
        assert!(
            (upper - std::f64::consts::FRAC_PI_2).abs() < 1.0e-8,
            "{upper}"
        );
        assert!(
            (lower - 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1.0e-8,
            "{lower}"
        );
    });
}

mod rolling_ball;

#[test]
fn a_seed_beside_the_wrong_leg_of_a_contact_pcurve_still_reaches_the_boundary() {
    use crate::xt::carrier::blend::{
        blend_boundary_parameter_from_contact_pcurve, BoundaryInverseTarget, ContactCurveSample,
    };
    use crate::xt::carrier::geometry_work::GeometryWorkBudget;
    use cadmpeg_ir::ids::SurfaceId;

    let support = SurfaceId::mint("test:model:entity#nx:test:contact-support").unwrap();
    let blend = SurfaceId::mint("test:model:entity#nx:test:contact-blend").unwrap();
    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        id: support.clone(),
        geometry: plane.clone(),
        source_object: None,
    });
    let legs = test_pcurve(
        1,
        vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0],
        vec![
            Point2::new(0.0, 0.0),
            Point2::new(4.0, 0.0),
            Point2::new(4.0, 1.0),
            Point2::new(0.0, 1.0),
        ],
        None,
    );
    let boundary = test_pcurve(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point2::new(1.0, 1.0), Point2::new(2.0, 1.0)],
        None,
    );
    crate::test_support::with_decode_context(|ctx| {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        for seed in [0.2, 2.9] {
            let found = blend_boundary_parameter_from_contact_pcurve(
                &index,
                &ContactCurveSample {
                    support: &support,
                    support_geometry: &plane,
                    contact_pcurve: &legs,
                    blend: &blend,
                    support_ordinal: 0,
                    support_pcurve: &boundary,
                    curve_parameter: 0.0,
                },
                BoundaryInverseTarget {
                    point: Point3::new(1.0, 1.0, 0.0),
                    seed: Some(Point2::new(seed, 0.0)),
                    tolerance: EPS_TOPOLOGY_TOLERANCE,
                },
                &GeometryWorkBudget::from_context(ctx, 100_000),
            )
            .unwrap()
            .expect("the far leg passes through the point");
            assert!((found.u - 2.75).abs() < EPS_TOPOLOGY_TOLERANCE);
        }
    });
}
