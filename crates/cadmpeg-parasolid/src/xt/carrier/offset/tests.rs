// SPDX-License-Identifier: Apache-2.0

use super::super::geometry_work::GeometryWorkBudget;
use super::super::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK;
use super::sample_count::CoarseSampleCount;
use super::test_support::offset_surface_parameters_with_tolerance;
use super::{
    certified_offset_cache_fit_with_budget, coarse_surface_sample_counts,
    offset_support_control_hull_excludes_point,
    refine_offset_surface_parameters_with_index_and_budget, OffsetSamples,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::NonNegativeLength;

#[test]
fn offset_domain_lookup_preserves_depth_refusals() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    let mut ir = CadIr::empty();
    let surface = SurfaceId::mint("test:model:surface#unknown").unwrap();
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        source_object: None,
    });
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 0;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let first = super::surface_parameter_domain_with_index(&index, &surface, &ctx).unwrap_err();
    assert_eq!(first.dimension, ResourceDimension::RecursionDepth);
    assert_eq!((first.limit, first.used, first.additional), (0, 0, 1));
    assert_eq!(
        super::surface_parameter_domain_with_index(&index, &surface, &ctx).unwrap_err(),
        first
    );
    assert!(
        matches!(ctx.finish_session(), Err(cadmpeg_core::CodecError::ResourceLimit(sticky)) if sticky == first)
    );
}

#[test]
fn support_parameter_surface_walk_unwraps_placed_layers() {
    use cadmpeg_ir::geometry::{analytic::PlaneSurface, PlacedSurface};
    use cadmpeg_ir::transform::Transform;

    let mut solved = SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0., 0., 0.),
            Vector3::new(0., 0., 1.),
            Vector3::new(1., 0., 0.),
        )
        .expect("plane"),
    );
    for _ in 0..4 {
        solved = SolvedSurfaceGeometry::Transformed(
            PlacedSurface::try_new(Box::new(solved), Transform::identity())
                .expect("placed surface"),
        );
    }
    let surface = SurfaceGeometry::Solved(solved);
    assert_eq!(
        super::surface_parameters(&surface, [2., 3.])
            .expect("finite point")
            .get(),
        Point2::new(2000., 3000.)
    );
}

#[test]
fn pcurve_parameter_normalization_scales_planar_controls() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};

    let original = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0., 0., 1., 1.],
            vec![Point2::new(1., 2.), Point2::new(3., 4.)],
            Some(vec![2., 1.]),
            false,
        )
        .expect("curve"),
    };
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0., 0., 0.),
            Vector3::new(0., 0., 1.),
            Vector3::new(1., 0., 0.),
        )
        .expect("plane"),
    ));
    let mut edited = original.clone();
    assert_eq!(
        super::normalize_pcurve_parameters(&mut edited, &surface),
        Some(())
    );
    let PcurveGeometry::Nurbs { nurbs } = edited else {
        panic!("NURBS carrier");
    };
    assert_eq!(
        nurbs.control_points(),
        vec![
            cadmpeg_ir::units::FinitePoint2::new(Point2::new(1000., 2000.)).unwrap(),
            cadmpeg_ir::units::FinitePoint2::new(Point2::new(3000., 4000.)).unwrap()
        ]
    );
    assert_eq!(nurbs.pole_rows().weights(), Some(vec![2., 1.]));
}

#[test]
fn coarse_surface_search_samples_a_wide_finite_nurbs_domain() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::geometry::Surface;

    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = CadIr::empty();
        let surface = SurfaceId::mint("test:model:entity#nx:test:wide-coarse-surface")
            .expect("identity grammar");
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                NurbsSurface::from_lanes(
                    NurbsSurfaceAxis::new(1, vec![-f64::MAX, -f64::MAX, f64::MAX, f64::MAX], false),
                    NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                    NurbsSurfaceLanes::new(
                        vec![
                            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                            vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 1.0, 0.0)],
                        ],
                        None,
                    ),
                    false,
                )
                .expect("finite wide surface"),
            )),
            source_object: None,
        });
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let geometry_budget =
            GeometryWorkBudget::from_context(geometry_ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        let parameters = super::coarse_model_surface_parameters(
            &index,
            &surface,
            Point3::new(1.0, 0.5, 0.0),
            [[-f64::MAX, f64::MAX], [0.0, 1.0]],
            &geometry_budget,
        )
        .expect("evaluation stays within session limits")
        .expect("finite grid candidate");
        assert!(parameters.is_finite());
        assert_eq!(parameters.u, 0.0);
    });
}

#[test]
fn offset_derivative_step_remains_finite_across_a_wide_domain() {
    let step = super::parameter_derivative_step(0.0, Some([-f64::MAX, f64::MAX]));
    assert!(step.is_finite() && step > 0.0);
}

#[test]
fn damped_rank_deficient_solve_preserves_scale() {
    const RELATIVE_ERROR: f64 = 2e-12;
    for a in [1e-200, 1.0, 1e200] {
        let step = super::solve_damped_least_squares_4x4(
            [
                [a, 0.0, 0.0, 0.0],
                [0.0, a, 0.0, 0.0],
                [0.0, 0.0, a, 0.0],
                [0.0; 4],
            ],
            [a, a, a, 0.0],
        )
        .unwrap();
        for value in &step[..3] {
            assert!((value - 1.0).abs() <= RELATIVE_ERROR);
        }
        assert_eq!(step[3], 0.0);
    }
}

#[test]
fn a_surface_the_index_does_not_hold_and_the_depth_limit_both_sample_at_the_ceiling() {
    let absent =
        SurfaceId::mint("test:model:entity#synthetic:absent-surface").expect("identity grammar");
    let ir = CadIr::empty();
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);

    assert_eq!(
        coarse_surface_sample_counts(
            &index,
            &absent,
            0,
            &cadmpeg_core::decode::test_support::service_decode_context()
        )
        .unwrap(),
        [CoarseSampleCount::unknown(); 2]
    );
    assert_eq!(
        coarse_surface_sample_counts(
            &index,
            &absent,
            32,
            &cadmpeg_core::decode::test_support::service_decode_context()
        )
        .unwrap(),
        [CoarseSampleCount::unknown(); 2]
    );
}

#[test]
fn pointwise_offset_rejection_preserves_the_adaptive_budget() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let coordinates = [0.0, 0.5, 1.0];
        let square_controls = [0.0, 0.0, 1.0];
        let support = NurbsSurface::from_lanes(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                false,
            ),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                false,
            ),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                (0..3)
                    .map(|u| {
                        (0..3)
                            .map(|v| {
                                Point3::new(
                                    coordinates[u],
                                    coordinates[v],
                                    square_controls[u] + square_controls[v],
                                )
                            })
                            .collect()
                    })
                    .collect(),
                None,
            ),
            false,
        )
        .expect("valid offset support");
        let mut candidate = support.clone();
        candidate
            .try_map_control_points(|index, pole| {
                let mut pole = pole.get();
                if index == 4 {
                    pole.z += 1.0;
                }
                cadmpeg_ir::units::FinitePoint3::new(pole).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                        "control_points contains a non-finite point".into(),
                    )
                })
            })
            .expect("finite offset-support test pole edit");
        let support = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(support));
        let candidate = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(candidate));
        let budget = GeometryWorkBudget::from_context(geometry_ctx, 200);
        let support_id = SurfaceId::mint("test:model:entity#synthetic:offset-support")
            .expect("identity grammar");
        let candidate_id = SurfaceId::mint("test:model:entity#synthetic:offset-candidate")
            .expect("identity grammar");

        assert!(certified_offset_cache_fit_with_budget(
            (&support_id, &support),
            (&candidate_id, &candidate),
            0.0,
            NonNegativeLength::new(0.01).expect("nonnegative tolerance"),
            &mut OffsetSamples::default(),
            &budget,
        )
        .expect("evaluation stays within session limits")
        .is_none());
        assert!(budget.consumed() > 0);
        assert!(!budget.exhausted());
    });
}

#[test]
fn positive_weight_control_hull_bounds_offset_queries() {
    let support =
        SurfaceId::mint("test:model:entity#synthetic:hull-support").expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        id: support.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    false,
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    false,
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                    vec![
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                        vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                    ],
                    Some([1.0; 4].to_vec())
                        .map(|values| values.chunks(2_usize).map(<[_]>::to_vec).collect()),
                ),
                false,
            )
            .expect("valid rational hull support"),
        )),
        source_object: None,
    });
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);

    assert!(offset_support_control_hull_excludes_point(
        &index,
        &support,
        Point3::new(100.0, 0.5, 0.0),
        1.1
    ));
    assert!(!offset_support_control_hull_excludes_point(
        &index,
        &support,
        Point3::new(2.0, 0.5, 0.0),
        1.1
    ));
}

#[test]
fn offset_inverse_continues_past_a_linear_support_boundary() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let support = SurfaceId::mint("test:model:entity#synthetic:linear-support")
            .expect("identity grammar");
        let offset =
            SurfaceId::mint("test:model:entity#synthetic:linear-offset").expect("identity grammar");
        let construction = cadmpeg_ir::ids::ProceduralSurfaceId::mint(
            "test:model:entity#synthetic:linear-offset-construction",
        )
        .expect("identity grammar");
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
            id: support.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                NurbsSurface::from_lanes(
                    cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        false,
                    ),
                    cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        false,
                    ),
                    cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                        vec![
                            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                            vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                        ],
                        None,
                    ),
                    false,
                )
                .expect("valid linear support"),
            )),
            source_object: None,
        });
        ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
            id: offset.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
            source_object: None,
        });
        ir.geometry
            .procedural_surfaces
            .push(cadmpeg_ir::geometry::ProceduralSurface::new(
                construction,
                ProceduralSurfaceDefinition::Offset(
                    cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                        support,
                        cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
                    )
                    .with_linear_support_extension(true),
                ),
                None,
            ));

        let fit_tolerance = f64::EPSILON.sqrt();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let target = Point3::new(3.0, 0.25, 1.0);
        let evaluated = cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &index,
            &offset,
            3.0,
            0.25,
        )
        .expect("linear offset evaluation")
        .get();
        assert!(Point3::distance(evaluated, target) <= fit_tolerance);
        assert!(!offset_support_control_hull_excludes_point(
            &index,
            &offset,
            target,
            fit_tolerance
        ));
        let parameters = offset_surface_parameters_with_tolerance(
            geometry_ctx,
            &ir,
            &offset,
            target,
            None,
            Some(fit_tolerance),
        )
        .expect("evaluation stays within session limits")
        .expect("linear support extension parameters");

        assert!((parameters.u - 3.0).abs() <= fit_tolerance);
        assert!((parameters.v - 0.25).abs() <= fit_tolerance);

        let geometry_budget =
            GeometryWorkBudget::from_context(geometry_ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        let refined = refine_offset_surface_parameters_with_index_and_budget(
            &index,
            &offset,
            target,
            Point2::new(2.5, 0.25),
            fit_tolerance,
            &geometry_budget,
        )
        .expect("evaluation stays within session limits")
        .expect("linear support extension refinement");
        assert!((refined.u - 3.0).abs() <= fit_tolerance);
        assert!((refined.v - 0.25).abs() <= fit_tolerance);

        let remote = Point3::new(3.0, 0.25, 1e200);
        assert!(offset_surface_parameters_with_tolerance(
            geometry_ctx,
            &ir,
            &offset,
            remote,
            Some(Point2::new(3.0, 0.25)),
            Some(1e190),
        )
        .expect("evaluation stays within session limits")
        .is_none());
        let geometry_budget =
            GeometryWorkBudget::from_context(geometry_ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        assert!(super::coarse_model_surface_parameters(
            &index,
            &offset,
            remote,
            [[0., 1.], [0., 1.]],
            &geometry_budget,
        )
        .expect("evaluation stays within session limits")
        .is_some());

        // Move the support to Z=-1 so its unit offset lies at Z=0. A small
        // off-surface residual is then representable without adding it to 1.
        let mut near_zero = ir.clone();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(support)) =
            &mut near_zero.geometry.surfaces[0].geometry
        else {
            panic!("the test support is a NURBS plane");
        };
        support
            .try_map_control_points(|_, point| {
                let mut point = point.get();
                point.z = -1.0;
                cadmpeg_ir::units::FinitePoint3::new(point).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                        "control_points contains a non-finite point".into(),
                    )
                })
            })
            .expect("finite translated support");
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&near_zero);
        let target = Point3::new(3., 0.25, 1e-200);
        assert!(offset_surface_parameters_with_tolerance(
            geometry_ctx,
            &near_zero,
            &offset,
            target,
            Some(Point2::new(3., 0.25)),
            Some(1e-210),
        )
        .expect("evaluation stays within session limits")
        .is_none());
        let geometry_budget =
            GeometryWorkBudget::from_context(geometry_ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        assert!(refine_offset_surface_parameters_with_index_and_budget(
            &index,
            &offset,
            target,
            Point2::new(3., 0.25),
            1e-210,
            &geometry_budget,
        )
        .expect("evaluation stays within session limits")
        .is_none());
    });
}
#[test]
fn intersection_null_vector_is_invariant_under_row_scaling() {
    for a in [1e-200, 1e-5, 1., 1e100, 1e200] {
        let v =
            super::null_vector_3x4([[a, 0., -a, 0.], [0., a, 0., 0.], [0., 0., 0., -a]]).unwrap();
        assert_eq!(v[0], v[2]);
        assert_eq!(v[1], 0.);
        assert_eq!(v[3], 0.);
        assert!((v[0].abs() - std::f64::consts::FRAC_1_SQRT_2).abs() <= f64::EPSILON);
    }
    assert!(super::null_vector_3x4([[0.; 4]; 3]).is_none());
}
#[test]
fn derivative_bounds_ignore_common_weight_scale() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};

    for weight in [1., 1e-300, 1e-200, 1e-120, 1e120, 1e200, 1e300] {
        let axis = NurbsSurfaceAxis::new(1, vec![0., 0., 1., 1.], false);
        let surface = NurbsSurface::from_lanes(
            axis.clone(),
            axis,
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0., 0., 0.), Point3::new(0., 1., 0.)],
                    vec![Point3::new(1., 0., 0.), Point3::new(1., 1., 0.)],
                ],
                Some(vec![vec![weight, weight], vec![weight, weight]]),
            ),
            false,
        )
        .unwrap();
        let net = super::HomogeneousSurfaceNet::from_homogeneous_surface(&surface).unwrap();
        let derivatives = super::RationalSurfaceDerivativeNets::from_net(&net).unwrap();
        let bounds =
            super::rational_surface_derivative_bounds_with_nets(&net, &derivatives, 0.5, 0.5)
                .unwrap();
        assert!((bounds.u - 1.).abs() <= 16. * f64::EPSILON);
        assert!((bounds.v - 1.).abs() <= 16. * f64::EPSILON);
        assert_eq!([bounds.uu, bounds.uv, bounds.vv], [0., 0., 0.]);
    }
}

#[test]
fn translation_normal_rejects_constant_parameter_axes() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};
    for degrees in [[0, 0], [0, 1], [1, 0]] {
        let axes = degrees.map(|degree| {
            let knots = if degree == 0 {
                vec![0., 1.]
            } else {
                vec![0., 0., 1., 1.]
            };
            NurbsSurfaceAxis::new(degree, knots, false)
        });
        let points = (0..=degrees[0])
            .map(|u| {
                (0..=degrees[1])
                    .map(|v| Point3::new(f64::from(u), f64::from(v), 0.))
                    .collect()
            })
            .collect();
        let [u, v] = axes;
        let surface = NurbsSurface::from_lanes(u, v, NurbsSurfaceLanes::new(points, None), false)
            .expect("a degree-zero axis can contain a single pole");
        assert!(super::translation_net_normal(&surface).is_none());
    }
}

/// The cylinder of radius `radius` about the z axis through the origin,
/// optionally placed by a translation of `x` along x, under an offset of
/// `distance` with a linear support extension, which leaves the
/// parameters unclamped.
fn offset_cylinder_model(
    support_origin_x: f64,
    placed_x: Option<f64>,
    radius: f64,
    distance: f64,
) -> (CadIr, SurfaceId) {
    let support = SurfaceId::mint("test:nx:surface#cylinder-support").expect("identity grammar");
    let offset = SurfaceId::mint("test:nx:surface#cylinder-offset").expect("identity grammar");
    let construction =
        cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:nx:procedural#cylinder-offset")
            .expect("identity grammar");
    let cylinder = SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(support_origin_x, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("valid CylinderSurface fixture"),
    );
    let geometry = match placed_x {
        Some(x) => SolvedSurfaceGeometry::Transformed(
            cadmpeg_ir::geometry::PlacedSurface::try_new(
                Box::new(cylinder),
                cadmpeg_ir::transform::Transform::affine([
                    [1.0, 0.0, 0.0, x],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ])
                .expect("affine transform"),
            )
            .expect("valid PlacedSurface fixture"),
        ),
        None => cylinder,
    };
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([
        cadmpeg_ir::geometry::Surface {
            id: support.clone(),
            geometry: SurfaceGeometry::Solved(geometry),
            source_object: None,
        },
        cadmpeg_ir::geometry::Surface {
            id: offset.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
            source_object: None,
        },
    ]);
    ir.geometry
        .procedural_surfaces
        .push(cadmpeg_ir::geometry::ProceduralSurface::new(
            construction,
            ProceduralSurfaceDefinition::Offset(
                cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                    support,
                    cadmpeg_ir::scalar::FiniteReal::new(distance).unwrap(),
                )
                .with_linear_support_extension(true),
            ),
            None,
        ));
    (ir, offset)
}

/// Refine from `u = -1.2` toward the offset point at `u = 0.3` on an offset
/// cylinder of total radius 1e307 whose axis lies at x = 1.701e308. The
/// first Gauss-Newton step lands near `u = -0.2`, where x exceeds the
/// finite range; the search halves it and converges.
fn refine_across_the_overflowing_step(ir: &CadIr, offset: &SurfaceId) -> Option<Point2> {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let axis_x = 1.701e308;
        let radius = 1.0e307;
        let target = Point3::new(axis_x + radius * 0.3_f64.cos(), radius * 0.3_f64.sin(), 0.0);
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let first_candidate = cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &index,
            offset,
            -0.2,
            0.0,
        );
        assert!(
            matches!(
                first_candidate,
                Err(cadmpeg_ir::eval::EvaluationFailure::NonFinite(_))
            ),
            "{first_candidate:?}"
        );
        let geometry_budget =
            GeometryWorkBudget::from_context(geometry_ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        refine_offset_surface_parameters_with_index_and_budget(
            &index,
            offset,
            target,
            Point2::new(-1.2, 0.0),
            1.0e295,
            &geometry_budget,
        )
        .expect("evaluation stays within session limits")
    })
}

#[test]
fn the_offset_refinement_halves_a_step_whose_offset_point_overflows() {
    // The support point stays finite; its offset leaves the finite range.
    let (ir, offset) = offset_cylinder_model(1.701e308, None, 5.0e306, 5.0e306);
    let refined =
        refine_across_the_overflowing_step(&ir, &offset).expect("the halved step converges");
    assert!((refined.u - 0.3).abs() <= 1.0e-9, "{refined:?}");
}

#[test]
fn the_offset_refinement_halves_a_step_whose_placed_support_point_overflows() {
    // The placed support point itself leaves the finite range.
    let (ir, offset) = offset_cylinder_model(0.0, Some(1.701e308), 1.0e307 - 1.0e290, 1.0e290);
    let refined =
        refine_across_the_overflowing_step(&ir, &offset).expect("the halved step converges");
    assert!((refined.u - 0.3).abs() <= 1.0e-9, "{refined:?}");
}

/// Tolerance of a revolved millimetre point evaluated in binary64.
const REVOLVED_POINT_TOLERANCE: f64 = 1.0e-12;

/// A revolution about the `z` axis of the curve `profile`, with that curve,
/// and the identity of the revolved surface.
fn axis_revolution_on(
    profile: cadmpeg_ir::geometry::CurveGeometry,
) -> (CadIr, SurfaceGeometry, SurfaceId) {
    let directrix = cadmpeg_ir::ids::CurveId::mint("test:model:curve#profile").expect("identity");
    let construction =
        cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:model:spin#0").expect("identity");
    let surface_id = SurfaceId::mint("test:model:surface#spin").expect("identity");
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(cadmpeg_ir::geometry::Curve {
        id: directrix.clone(),
        geometry: profile,
        parameter_range: None,
        source_object: None,
    });
    ir.geometry
        .procedural_surfaces
        .push(cadmpeg_ir::geometry::ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::AxisRevolution(
                cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction::try_new(
                    directrix,
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .expect("a unit axis"),
            ),
            None,
        ));
    let surface = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        id: surface_id.clone(),
        geometry: surface.clone(),
        source_object: None,
    });
    (ir, surface, surface_id)
}

/// Push an offset of `support` by `distance` onto `ir` and return its
/// geometry and identity.
fn push_offset(ir: &mut CadIr, support: SurfaceId, distance: f64) -> (SurfaceGeometry, SurfaceId) {
    let ordinal = ir.geometry.procedural_surfaces.len();
    let construction =
        cadmpeg_ir::ids::ProceduralSurfaceId::mint(format!("test:model:offset#{ordinal}"))
            .expect("identity");
    let surface_id =
        SurfaceId::mint(format!("test:model:surface#offset{ordinal}")).expect("identity");
    ir.geometry
        .procedural_surfaces
        .push(cadmpeg_ir::geometry::ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::Offset(
                cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                    support,
                    cadmpeg_ir::scalar::FiniteReal::new(distance).expect("a finite distance"),
                ),
            ),
            None,
        ));
    let surface = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        id: surface_id.clone(),
        geometry: surface.clone(),
        source_object: None,
    });
    (surface, surface_id)
}

#[test]
fn an_offset_distance_follows_the_sense_oriented_serialized_normal() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    let line = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(10.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        )
        .expect("a unit line"),
    ));
    let (mut ir, _, spun_id) = axis_revolution_on(line);
    assert_eq!(super::offset_distance_factor(&ir, &spun_id, false), -1.0);
    assert_eq!(super::offset_distance_factor(&ir, &spun_id, true), 1.0);
    // `P(u, v) = (10 cos v, 10 sin v, u)` states `∂P/∂u × ∂P/∂v =
    // (-10 cos v, -10 sin v, 0)`: a serialized offset of 1 mm over a forward
    // SPUN_SURF moves the point at `v = 0`, `u = 2` towards the axis.
    let distance = super::offset_distance_factor(&ir, &spun_id, false);
    let (_, inner_id) = push_offset(&mut ir, spun_id, distance);
    assert_eq!(super::offset_distance_factor(&ir, &inner_id, false), -1.0);
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let point = cadmpeg_ir::eval::model_surface_point_by_id(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &index,
        &inner_id,
        0.0,
        2.0,
    )
    .expect("the offset evaluates")
    .get();
    assert!(
        Point3::distance(point, Point3::new(9.0, 0.0, 2.0)) <= REVOLVED_POINT_TOLERANCE,
        "{point:?}"
    );

    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("a plane"),
    ));
    let plane_id = SurfaceId::mint("test:model:surface#plane").expect("identity");
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        id: plane_id.clone(),
        geometry: plane,
        source_object: None,
    });
    let (_, plane_offset) = push_offset(&mut ir, plane_id.clone(), 1.0);
    assert_eq!(super::offset_distance_factor(&ir, &plane_id, false), 1.0);
    assert_eq!(super::offset_distance_factor(&ir, &plane_id, true), -1.0);
    assert_eq!(
        super::offset_distance_factor(&ir, &plane_offset, true),
        -1.0
    );
    assert_eq!(
        super::serialized_offset_distance_factor(&ir, &plane_offset),
        1.0
    );
}

#[test]
fn a_serialized_lane_on_an_offset_cylinder_continues_across_the_seam() {
    use std::f64::consts::TAU;
    let (ir, offset) = offset_cylinder_model(0.0, None, 10.0, 2.0);
    let geometry = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == offset)
        .map(|surface| surface.geometry.clone())
        .expect("the offset surface");
    let maps = super::SupportParameterMaps::default();
    let periods = maps.periods(&ir, &geometry);
    assert_eq!(periods, [Some(TAU), None]);
    assert_eq!(
        periods,
        super::surface_parameter_periods_with_index(
            &cadmpeg_ir::index::ModelIndex::new_model_only(&ir),
            &offset
        )
    );
    let map = maps.get(&ir, &geometry).expect("an offset of a cylinder");
    // Serialized cylinder parameters are the angle and the axial length in
    // metres; the lane crosses the seam between its first two samples.
    let lane = [[TAU - 0.02, 0.001], [0.03, 0.002], [0.08, 0.003]]
        .map(|pair| cadmpeg_ir::units::FiniteVector::new(pair).expect("finite"));
    let side = super::intersection_side(
        Some((&offset, Some((map, periods)))),
        Some((&lane, &[0.0, 1.0, 2.0])),
    )
    .expect("a side");
    let Some(cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs }) =
        side.pcurve.as_ref().map(|pcurve| &pcurve.geometry)
    else {
        panic!("a degree-1 lane");
    };
    let expected = [
        Point2::new(TAU - 0.02, 1.0),
        Point2::new(TAU + 0.03, 2.0),
        Point2::new(TAU + 0.08, 3.0),
    ];
    for (actual, expected) in nurbs.pole_rows().raw_points().iter().zip(expected) {
        assert!((actual.u - expected.u).abs() <= 1.0e-12, "{actual:?}");
        assert!((actual.v - expected.v).abs() <= 1.0e-12, "{actual:?}");
    }
}

#[test]
fn a_procedural_surface_without_periods_of_its_own_has_those_of_its_cache() {
    use std::f64::consts::TAU;
    let (mut ir, offset) = offset_cylinder_model(0.0, None, 10.0, 2.0);
    let cylinder = ir.geometry.surfaces[0].geometry.solved().cloned();
    let cached = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == offset)
        .expect("the offset surface");
    let SurfaceGeometry::Procedural { cache, .. } = &mut cached.geometry else {
        panic!("a procedural surface");
    };
    *cache = cylinder;
    let geometry = cached.geometry.clone();
    ir.geometry.procedural_surfaces.clear();
    assert_eq!(
        super::SupportParameterMaps::default().periods(&ir, &geometry),
        [Some(TAU), None]
    );
    assert_eq!(
        super::surface_parameter_periods_with_index(
            &cadmpeg_ir::index::ModelIndex::new_model_only(&ir),
            &offset
        ),
        [Some(TAU), None]
    );
}

/// A derived lane of `surface` in `ir` after periodic continuation.
fn continued_lane(ir: &CadIr, surface: &SurfaceId, mut uv: Vec<Point2>) -> Vec<Point2> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    cadmpeg_ir::geometry::periods::unwrap_lane(
        super::surface_parameter_periods_with_index(&index, surface),
        &mut uv,
    );
    uv
}

fn assert_lane_near(actual: &[Point2], expected: &[Point2]) {
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert!((actual.u - expected.u).abs() <= 1.0e-12, "{actual:?}");
        assert!((actual.v - expected.v).abs() <= 1.0e-12, "{actual:?}");
    }
}

#[test]
fn a_derived_lane_on_an_offset_cylinder_continues_across_the_seam() {
    use std::f64::consts::TAU;
    let (ir, offset) = offset_cylinder_model(0.0, None, 10.0, 2.0);
    let lane = continued_lane(
        &ir,
        &offset,
        vec![
            Point2::new(TAU - 0.02, 1.0),
            Point2::new(0.03, 2.0),
            Point2::new(0.08, 3.0),
        ],
    );
    assert_lane_near(
        &lane,
        &[
            Point2::new(TAU - 0.02, 1.0),
            Point2::new(TAU + 0.03, 2.0),
            Point2::new(TAU + 0.08, 3.0),
        ],
    );
}

/// The degree-one prism over a square ring of five poles, periodic in U on
/// `u_knots`, from `z = 0` to `z = 1`.
fn periodic_prism(u_knots: Vec<f64>) -> NurbsSurface {
    let poles = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (1.0, 0.0)]
        .into_iter()
        .map(|(x, y)| vec![Point3::new(x, y, 0.0), Point3::new(x, y, 1.0)])
        .collect::<Vec<_>>();
    NurbsSurface::from_lanes(
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, u_knots, true),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(poles, None),
        false,
    )
    .expect("a periodic B-surface")
}

#[test]
fn a_derived_lane_on_a_periodic_b_surface_continues_across_its_knot_domain_end() {
    // Degree-1 U knots `0 0 1 2 3 4 4` over five poles: the active knot
    // domain is [0, 4], so the U period is 4.
    let nurbs = periodic_prism(vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0]);
    let surface = SurfaceId::mint("test:model:surface#periodic-nurbs").expect("identity");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
        source_object: None,
    });
    let lane = continued_lane(
        &ir,
        &surface,
        vec![
            Point2::new(3.8, 0.2),
            Point2::new(0.1, 0.5),
            Point2::new(0.3, 0.9),
        ],
    );
    assert_lane_near(
        &lane,
        &[
            Point2::new(3.8, 0.2),
            Point2::new(4.1, 0.5),
            Point2::new(4.3, 0.9),
        ],
    );
}

#[test]
fn a_derived_lane_on_an_analytic_support_unwraps_its_angles() {
    use std::f64::consts::PI;
    let torus = SurfaceId::mint("test:model:surface#torus").expect("identity");
    let cylinder = SurfaceId::mint("test:model:surface#cylinder").expect("identity");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([
        cadmpeg_ir::geometry::Surface {
            id: torus.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
                cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
                    Point3::new(0., 0., 0.),
                    Vector3::new(0., 0., 1.),
                    Vector3::new(1., 0., 0.),
                    5.,
                    1.,
                )
                .expect("a torus"),
            )),
            source_object: None,
        },
        cadmpeg_ir::geometry::Surface {
            id: cylinder.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(0., 0., 0.),
                    Vector3::new(0., 0., 1.),
                    Vector3::new(1., 0., 0.),
                    1.,
                )
                .expect("a cylinder"),
            )),
            source_object: None,
        },
    ]);
    let lane = continued_lane(
        &ir,
        &torus,
        vec![
            Point2::new(-2.9, 2.6),
            Point2::new(-3.0, 2.95),
            Point2::new(3.1, -PI),
        ],
    );
    assert_eq!(lane[1], Point2::new(-3.0, 2.95));
    assert!((lane[2].u - (3.1 - 2. * PI)).abs() < 1e-12);
    assert!((lane[2].v - PI).abs() < 1e-12);

    let lane = continued_lane(
        &ir,
        &cylinder,
        vec![Point2::new(3.0, 2.95), Point2::new(-3.1, -PI)],
    );
    assert!((lane[1].u - (2. * PI - 3.1)).abs() < 1e-12);
    assert_eq!(lane[1].v, -PI);
}

#[test]
fn a_cached_procedural_periodic_nurbs_reports_its_parameter_periods() {
    let nurbs = periodic_prism(vec![0.5, 0.5, 1.5, 2.5, 3.5, 4.5, 4.5]);
    let surface = SurfaceId::mint("xt:s0:blend-surf#0").expect("id");
    let construction =
        cadmpeg_ir::ids::ProceduralSurfaceId::mint("xt:s0:blend#0").expect("procedural id");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: Some(SolvedSurfaceGeometry::Nurbs(nurbs)),
        },
        source_object: None,
    });
    let lane = continued_lane(
        &ir,
        &surface,
        vec![Point2::new(0.6, 0.5), Point2::new(4.4, 0.5)],
    );
    assert_lane_near(&lane, &[Point2::new(0.6, 0.5), Point2::new(0.4, 0.5)]);
}
