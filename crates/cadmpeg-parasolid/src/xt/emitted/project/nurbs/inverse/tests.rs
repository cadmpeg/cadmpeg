// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the NURBS edge-pcurve inverse.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::math::Point3;

use super::*;

/// The fit sampler's smallest test parameter domain.
const SMALL_PARAMETER_DOMAIN: f64 = 1e-12;

fn with_test_context<T>(f: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("test context");
    f(&ctx)
}

fn test_nurbs_curve(
    degree: u32,
    knots: Vec<f64>,
    control_points: Vec<Point3>,
    weights: Option<Vec<f64>>,
) -> NurbsCurve {
    NurbsCurve::from_lanes(degree, knots, control_points, weights, false)
        .expect("valid test NURBS curve")
}

fn test_nurbs_surface(
    [u_degree, v_degree]: [u32; 2],
    u_knots: Vec<f64>,
    v_knots: Vec<f64>,
    [_u_count, v_count]: [u32; 2],
    control_points: &[Point3],
    weights: Option<Vec<f64>>,
) -> NurbsSurface {
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(u_degree, u_knots, false),
        NurbsSurfaceAxis::new(v_degree, v_knots, false),
        NurbsSurfaceLanes::new(
            control_points
                .chunks(cadmpeg_core::decode::index_from_u32(v_count))
                .map(<[_]>::to_vec)
                .collect(),
            weights.map(|values| {
                values
                    .chunks(cadmpeg_core::decode::index_from_u32(v_count))
                    .map(<[_]>::to_vec)
                    .collect()
            }),
        ),
        false,
    )
    .expect("valid test NURBS surface")
}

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
fn interior_ruled_surface_line_has_affine_isoparametric_inverse() {
    let surface = test_nurbs_surface(
        [1, 1],
        vec![0.0, 0.0, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
        [2, 2],
        &[
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(2.0, 1.0, 0.0),
        ],
        None,
    );
    let geometry = match with_test_context(|ctx| {
        super::ruled_surface_line_pcurve(
            ctx,
            &surface,
            cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::V,
            cadmpeg_ir::math::Point3::new(0.0, 0.5, 0.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
        )
    })
    .expect("ruling evaluation")
    {
        crate::xt::emitted::project::InverseResolution::Unique(geometry) => geometry,
        crate::xt::emitted::project::InverseResolution::NoMatch => {
            panic!("interior ruling did not match")
        }
        crate::xt::emitted::project::InverseResolution::Ambiguous => {
            panic!("interior ruling was ambiguous")
        }
    };
    let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line_pcurve) = geometry else {
        panic!("expected affine line pcurve");
    };
    let origin = line_pcurve.origin().as_raw();
    let direction = line_pcurve.direction().as_raw();
    assert!(origin.u.abs() < 1.0e-12);
    assert!((origin.v - 0.5).abs() < 1.0e-12);
    assert!((direction.u - 2.0 / 3.0).abs() < 1.0e-12);
    assert!(direction.v.abs() < 1.0e-12);
}

#[test]
fn interior_linear_axis_rational_nurbs_isocurve_has_exact_pcurve() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("test context");
    let surface = test_nurbs_surface(
        [2, 1],
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![-0.1, -0.1, 0.9, 0.9],
        [3, 2],
        &[
            cadmpeg_ir::math::Point3::new(0.0, 0.0, -1.0),
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 3.0),
            cadmpeg_ir::math::Point3::new(1.0, 1.0, -1.0),
            cadmpeg_ir::math::Point3::new(1.0, 1.0, 3.0),
            cadmpeg_ir::math::Point3::new(2.0, 0.0, -1.0),
            cadmpeg_ir::math::Point3::new(2.0, 0.0, 3.0),
        ],
        Some(vec![1.0, 1.0, 2.0, 2.0, 1.0, 1.0]),
    );
    let curve = test_nurbs_curve(
        2,
        surface.u_knots().to_vec(),
        vec![
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 1.0, 0.0),
            cadmpeg_ir::math::Point3::new(2.0, 0.0, 0.0),
        ],
        Some(vec![1.0, 2.0, 1.0]),
    );
    let geometry =
        match super::nurbs_isocurve_pcurve(&ctx, &surface, &curve).expect("isocurve lanes pair") {
            crate::xt::emitted::project::InverseResolution::Unique(geometry) => geometry,
            crate::xt::emitted::project::InverseResolution::NoMatch => {
                panic!("interior isocurve did not match")
            }
            crate::xt::emitted::project::InverseResolution::Ambiguous => {
                panic!("interior isocurve was ambiguous")
            }
        };
    let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line_pcurve) = geometry else {
        panic!("expected isoparametric line pcurve");
    };
    let origin = line_pcurve.origin().as_raw();
    let direction = line_pcurve.direction().as_raw();
    assert!(origin.u.abs() < 1.0e-12);
    assert!((origin.v - 0.15).abs() < 1.0e-12);
    assert!((direction.u - 1.0).abs() < 1.0e-12);
    assert!(direction.v.abs() < 1.0e-12);
}

#[test]
fn extended_nurbs_isocurve_clamps_the_carrier_before_matching() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("test context");
    let surface = test_nurbs_surface(
        [1, 1],
        vec![0.0, 0.0, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
        [2, 2],
        &[
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 1.0, 0.0),
        ],
        None,
    );
    let curve = test_nurbs_curve(
        1,
        vec![-1.0, -1.0, 2.0, 2.0],
        vec![
            cadmpeg_ir::math::Point3::new(0.5, -1.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.5, 2.0, 0.0),
        ],
        None,
    );
    let resolution = super::derive_nurbs_edge_pcurve(&ctx, &surface, &curve, [0.2, 0.8])
        .expect("isocurve lanes pair");
    let super::NurbsPcurveResolution::Exact(cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
        line_pcurve,
    )) = resolution
    else {
        panic!("extended isocurve was not certified");
    };
    let origin = line_pcurve.origin().as_raw();
    let direction = line_pcurve.direction().as_raw();
    assert!((origin.u - 0.5).abs() < 1e-12);
    assert!(origin.v.abs() < 1e-12);
    assert!(direction.u.abs() < 1e-12);
    assert!((direction.v - 1.0).abs() < 1e-12);
    let clamped = super::super::clamp_nurbs_curve_to_domain(&curve, [0.0, 1.0])
        .expect("the clamped lanes are a curve")
        .expect("clamped segment");
    let expected = cadmpeg_ir::eval::nurbs_surface_isocurve(
        &ctx,
        &surface,
        cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::U,
        0.5,
    )
    .expect("build the NURBS surface isocurve")
    .expect("surface isocurve");
    assert!(crate::xt::emitted::project::nurbs::nurbs_representation_matches(&expected, &clamped));
}

#[test]
fn extended_quadratic_isocurve_preserves_the_inserted_homogeneous_segment() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("test context");
    let surface = test_nurbs_surface(
        [1, 2],
        vec![0.0, 0.0, 1.0, 1.0],
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        [2, 3],
        &[
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.0, 0.5, 0.0),
            cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.5, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 1.0, 0.0),
        ],
        None,
    );
    let curve = test_nurbs_curve(
        2,
        vec![-1.0, -1.0, -1.0, 2.0, 2.0, 2.0],
        vec![
            cadmpeg_ir::math::Point3::new(0.5, -1.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.5, 0.5, 0.0),
            cadmpeg_ir::math::Point3::new(0.5, 2.0, 0.0),
        ],
        None,
    );
    let resolution = super::derive_nurbs_edge_pcurve(&ctx, &surface, &curve, [0.1, 0.9])
        .expect("isocurve lanes pair");
    assert!(
        matches!(resolution, super::NurbsPcurveResolution::Exact(cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
                        line_pcurve,
                    )) if {
                        let origin = line_pcurve.origin().as_raw();
        let direction = line_pcurve.direction().as_raw();
                        (origin.u - 0.5).abs() <= f64::EPSILON * 64.0
                            && origin.v.abs() <= f64::EPSILON * 64.0
                            && direction.u.abs() <= f64::EPSILON * 64.0
                            && (direction.v - 1.0).abs() <= f64::EPSILON * 64.0
                    })
    );
    let clamped = super::super::clamp_nurbs_curve_to_domain(&curve, [0.0, 1.0])
        .expect("the clamped lanes are a curve")
        .expect("clamped quadratic segment");
    let expected = cadmpeg_ir::eval::nurbs_surface_isocurve(
        &ctx,
        &surface,
        cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::U,
        0.5,
    )
    .expect("build the NURBS surface isocurve")
    .expect("quadratic surface isocurve");
    assert!(crate::xt::emitted::project::nurbs::nurbs_representation_matches(&expected, &clamped));
}

#[test]
fn extended_rational_isocurve_compares_weights_after_homogeneous_clamping() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("test context");
    let surface = test_nurbs_surface(
        [1, 1],
        vec![0.0, 0.0, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
        [2, 2],
        &[
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 1.0, 0.0),
        ],
        Some(vec![1.0, 1.2, 1.0, 1.2]),
    );
    let curve = test_nurbs_curve(
        1,
        vec![-1.0, -1.0, 2.0, 2.0],
        vec![
            cadmpeg_ir::math::Point3::new(0.5, -1.5, 0.0),
            cadmpeg_ir::math::Point3::new(0.5, 2.4 / 1.4, 0.0),
        ],
        Some(vec![0.8, 1.4]),
    );
    let resolution = super::derive_nurbs_edge_pcurve(&ctx, &surface, &curve, [0.2, 0.8])
        .expect("isocurve lanes pair");
    assert!(
        matches!(resolution, super::NurbsPcurveResolution::Exact(cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
                        line_pcurve,
                    )) if {
                        let origin = line_pcurve.origin().as_raw();
        let direction = line_pcurve.direction().as_raw();
                        (origin.u - 0.5).abs() <= f64::EPSILON * 64.0
                            && origin.v.abs() <= f64::EPSILON * 64.0
                            && direction.u.abs() <= f64::EPSILON * 64.0
                            && (direction.v - 1.0).abs() <= f64::EPSILON * 64.0
                    })
    );
    let clamped = super::super::clamp_nurbs_curve_to_domain(&curve, [0.0, 1.0])
        .expect("the clamped lanes are a curve")
        .expect("clamped rational segment");
    let expected = cadmpeg_ir::eval::nurbs_surface_isocurve(
        &ctx,
        &surface,
        cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::U,
        0.5,
    )
    .expect("build the NURBS surface isocurve")
    .expect("rational surface isocurve");
    assert!(crate::xt::emitted::project::nurbs::nurbs_representation_matches(&expected, &clamped));
}

#[test]
fn degree_one_nurbs_cache_pcurve_keeps_measured_chordal_error() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("test context");
    let surface = test_nurbs_surface(
        [2, 1],
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
        [3, 2],
        &[
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.5, 0.0, 1.0),
            cadmpeg_ir::math::Point3::new(0.5, 1.0, 1.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 1.0, 0.0),
        ],
        None,
    );
    let curve = test_nurbs_curve(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
        ],
        None,
    );
    let resolution = super::derive_nurbs_edge_pcurve(&ctx, &surface, &curve, [0.0, 1.0])
        .expect("isocurve lanes pair");
    let super::NurbsPcurveResolution::Cache {
        geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs },
        fit_tolerance,
    } = resolution
    else {
        panic!("degree-one cache was not accepted");
    };
    assert_eq!(nurbs.degree(), 1);
    assert_eq!(nurbs.knots(), curve.knots());
    assert_eq!(nurbs.control_points().len(), 2);
    assert!(nurbs.weights().is_none());
    assert!(!nurbs.periodic());
    assert!(fit_tolerance > 0.4);
    assert!(fit_tolerance < 0.6);
}

#[test]
fn off_surface_nurbs_edge_is_classified_before_cache_inversion() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("test context");
    let surface = test_nurbs_surface(
        [1, 1],
        vec![0.0, 0.0, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
        [2, 2],
        &[
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 1.0, 0.0),
        ],
        None,
    );
    let curve = test_nurbs_curve(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 10.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.0, 10.0),
        ],
        None,
    );
    assert!(matches!(
        super::derive_nurbs_edge_pcurve(&ctx, &surface, &curve, [0.0, 1.0])
            .expect("isocurve lanes pair"),
        super::NurbsPcurveResolution::OffSurface
    ));
}

#[test]
fn v_linear_surface_line_has_axis_symmetric_inverse() {
    let surface = test_nurbs_surface(
        [2, 1],
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
        [3, 2],
        &[
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.5, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.5, 1.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 1.0, 0.0),
        ],
        None,
    );
    let geometry = match with_test_context(|ctx| {
        super::ruled_surface_line_pcurve(
            ctx,
            &surface,
            cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::U,
            cadmpeg_ir::math::Point3::new(0.5, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
        )
    })
    .expect("ruling evaluation")
    {
        crate::xt::emitted::project::InverseResolution::Unique(geometry) => geometry,
        crate::xt::emitted::project::InverseResolution::NoMatch => {
            panic!("transposed ruling did not match")
        }
        crate::xt::emitted::project::InverseResolution::Ambiguous => {
            panic!("transposed ruling was ambiguous")
        }
    };
    let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line_pcurve) = geometry else {
        panic!("expected affine line pcurve");
    };
    let origin = line_pcurve.origin().as_raw();
    let direction = line_pcurve.direction().as_raw();
    assert!((origin.u - 0.5).abs() < 1.0e-8);
    assert!(origin.v.abs() < 1.0e-12);
    assert!(direction.u.abs() < 1.0e-12);
    assert!((direction.v - 1.0).abs() < 1.0e-12);
}

#[test]
fn repeated_ruled_surface_line_candidates_are_ambiguous() {
    let surface = test_nurbs_surface(
        [1, 2],
        vec![0.0, 0.0, 1.0, 1.0],
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        [2, 3],
        &[
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 1.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
        ],
        None,
    );
    assert!(matches!(
        with_test_context(|ctx| super::ruled_surface_line_pcurve(
            ctx,
            &surface,
            cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::V,
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
        ))
        .expect("ruling evaluation"),
        crate::xt::emitted::project::InverseResolution::Ambiguous
    ));
}

#[test]
fn degree_one_nurbs_cache_pcurve_continues_across_a_periodic_seam() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("test context");
    // A closed ring in v whose seam at v = 0 lies inside the flat side x = 1.
    let ring = [(1.0, 0.0), (1.0, 1.0), (-1.0, 0.0), (1.0, -1.0), (1.0, 0.0)];
    let rows = [0.0, 1.0].map(|z| {
        ring.map(|(x, y)| cadmpeg_ir::math::Point3::new(x, y, z))
            .to_vec()
    });
    let surface = cadmpeg_ir::geometry::nurbs::NurbsSurface::from_lanes(
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
            true,
        ),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(rows.to_vec(), None),
        false,
    )
    .expect("closed ring surface");
    let curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![
            cadmpeg_ir::math::Point3::new(1.0, 0.5, 0.5),
            cadmpeg_ir::math::Point3::new(1.0, -0.5, 0.5),
        ],
        None,
        false,
    )
    .expect("seam curve");

    let (lanes, fit_tolerance) =
        super::nurbs_degree_one_cache_lanes(&ctx, &surface, &curve, [0.0, 1.0])
            .unwrap_or_else(|_| panic!("the seam curve projects"))
            .expect("the seam curve has lanes");

    assert!((lanes[0].v - 0.5).abs() < 1.0e-9);
    assert!((lanes[1].v + 0.5).abs() < 1.0e-9);
    assert!((lanes[0].u - 0.5).abs() < 1.0e-9);
    assert!((lanes[1].u - 0.5).abs() < 1.0e-9);
    assert!(fit_tolerance < 1.0e-9);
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
        println!("SW d{d:e} samples{samples:?} uv{uv:?} reported_error={error} actual_midpoint_error={observed}");
        assert_eq!(error, observed);
        assert_eq!(samples.len(), 9);
        assert_eq!(samples.first(), Some(&0.0));
        assert_eq!(samples.last(), Some(&d));
    }
}

#[test]
fn numerical_0922_wide_domain_keeps_distinct_roots() {
    let r = crate::xt::emitted::project::unique_inverse_parameter(
        vec![(-5e307, 0.), (5e307, 0.)],
        1.0e-6,
        [-1e308, 1e308],
    );
    assert!(matches!(
        r,
        crate::xt::emitted::project::InverseResolution::Ambiguous
    ));
}

/// Model-space distance within which a derived pcurve reproduces its edge.
const PCURVE_REPRODUCTION_TOLERANCE_MM: f64 = 1e-9;

/// Asserts that the surface image of `pcurve` equals `curve` at evenly spaced
/// edge parameters of `range`.
fn assert_pcurve_reproduces_curve(
    ctx: &DecodeContext<'_>,
    surface: &NurbsSurface,
    curve: &NurbsCurve,
    pcurve: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
    range: [f64; 2],
) {
    for step in 0..=8_u32 {
        let parameter = range[0] + (range[1] - range[0]) * f64::from(step) / 8.0;
        let expected = crate::xt::emitted::evaluate::nurbs_curve_point(ctx, curve, parameter)
            .expect("evaluate the edge curve")
            .expect("finite edge point");
        let uv = crate::xt::emitted::evaluate::pcurve_uv(ctx, pcurve, parameter)
            .expect("evaluate the pcurve")
            .expect("finite pcurve point")
            .get();
        let mapped = crate::xt::emitted::evaluate::nurbs_surface_point(ctx, surface, uv.u, uv.v)
            .expect("evaluate the surface")
            .expect("finite surface point");
        assert!(
            Point3::distance(expected.get(), mapped.get()) <= PCURVE_REPRODUCTION_TOLERANCE_MM,
            "pcurve leaves the edge at t = {parameter}"
        );
    }
}

fn exact_line(
    resolution: super::NurbsPcurveResolution,
) -> cadmpeg_ir::geometry::pcurve::PcurveGeometry {
    match resolution {
        super::NurbsPcurveResolution::Exact(
            geometry @ cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(_),
        ) => geometry,
        _ => panic!("expected an exact line pcurve"),
    }
}

#[test]
fn strict_isocurve_pcurve_follows_a_running_domain_that_starts_after_zero() {
    let surface = test_nurbs_surface(
        [1, 2],
        vec![0.5, 0.5, 1.5, 1.5],
        vec![2.0, 2.0, 2.0, 3.0, 3.0, 3.0],
        [2, 3],
        &[
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 4.0),
            Point3::new(1.0, 2.0, 4.0),
            Point3::new(2.0, 0.0, 4.0),
        ],
        Some(vec![1.0, 2.0, 1.0, 1.0, 2.0, 1.0]),
    );
    let curve = test_nurbs_curve(
        2,
        surface.v_knots().to_vec(),
        vec![
            Point3::new(0.0, 0.0, 1.0),
            Point3::new(1.0, 2.0, 1.0),
            Point3::new(2.0, 0.0, 1.0),
        ],
        Some(vec![1.0, 2.0, 1.0]),
    );
    let range = [2.2, 2.9];
    with_test_context(|ctx| {
        let pcurve = exact_line(
            super::derive_nurbs_edge_pcurve(ctx, &surface, &curve, range)
                .expect("isocurve lanes pair"),
        );
        assert_pcurve_reproduces_curve(ctx, &surface, &curve, &pcurve, range);
    });
}

#[test]
fn boundary_isocurve_pcurve_follows_a_running_domain_that_starts_after_zero() {
    let surface = test_nurbs_surface(
        [2, 1],
        vec![-3.0, -3.0, -3.0, -1.0, -1.0, -1.0],
        vec![0.25, 0.25, 0.75, 0.75],
        [3, 2],
        &[
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 3.0, 0.0),
            Point3::new(1.0, 0.0, 1.0),
            Point3::new(1.0, 3.0, 1.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(2.0, 3.0, 0.0),
        ],
        None,
    );
    let curve = test_nurbs_curve(
        1,
        surface.v_knots().to_vec(),
        vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 3.0, 0.0)],
        None,
    );
    let range = [0.3, 0.7];
    with_test_context(|ctx| {
        let pcurve = exact_line(
            super::derive_nurbs_edge_pcurve(ctx, &surface, &curve, range)
                .expect("isocurve lanes pair"),
        );
        assert_pcurve_reproduces_curve(ctx, &surface, &curve, &pcurve, range);
    });
}

#[test]
fn extended_isocurve_pcurve_follows_a_running_domain_that_starts_after_zero() {
    let surface = test_nurbs_surface(
        [1, 1],
        vec![0.25, 0.25, 1.25, 1.25],
        vec![3.0, 3.0, 5.0, 5.0],
        [2, 2],
        &[
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
        ],
        None,
    );
    let curve = test_nurbs_curve(
        1,
        vec![-1.75, -1.75, 2.25, 2.25],
        vec![Point3::new(-2.0, 0.5, 0.0), Point3::new(2.0, 0.5, 0.0)],
        None,
    );
    let range = [0.4, 1.1];
    with_test_context(|ctx| {
        let pcurve = exact_line(
            super::derive_nurbs_edge_pcurve(ctx, &surface, &curve, range)
                .expect("isocurve lanes pair"),
        );
        assert_pcurve_reproduces_curve(ctx, &surface, &curve, &pcurve, range);
    });
}

#[test]
fn ruled_line_pcurve_reproduces_its_vertices_on_a_running_domain_that_starts_after_zero() {
    let surface = test_nurbs_surface(
        [1, 1],
        vec![0.5, 0.5, 2.5, 2.5],
        vec![-4.0, -4.0, -1.0, -1.0],
        [2, 2],
        &[
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 3.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(2.0, 3.0, 0.0),
        ],
        None,
    );
    let origin = Point3::new(1.0, -1.0, 0.0);
    let direction = cadmpeg_ir::math::Vector3::new(0.0, 2.0, 0.0);
    with_test_context(|ctx| {
        let resolution = super::ruled_surface_line_pcurve(
            ctx,
            &surface,
            cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::U,
            origin,
            direction,
        )
        .expect("ruling evaluation");
        let crate::xt::emitted::project::InverseResolution::Unique(pcurve) = resolution else {
            panic!("expected one ruling");
        };
        let vertices = [Point3::new(1.0, 0.5, 0.0), Point3::new(1.0, 2.5, 0.0)];
        assert!(super::line_pcurve_reproduces_vertices(
            ctx, &surface, &pcurve, origin, direction, vertices,
        )
        .expect("evaluate the pcurve"));
        let shifted = cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                cadmpeg_ir::math::Point2::new(1.5, -4.0),
                cadmpeg_ir::math::Point2::new(0.0, 2.0),
            )
            .expect("line pcurve"),
        );
        assert!(!super::line_pcurve_reproduces_vertices(
            ctx, &surface, &shifted, origin, direction, vertices,
        )
        .expect("evaluate the pcurve"));
    });
}

#[test]
fn pcurve_vertex_miss_pairs_the_ends_with_the_nearer_vertex_order() {
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 10.0, 0.0)],
                vec![Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 10.0, 0.0)],
            ],
            None,
        ),
        false,
    )
    .expect("planar surface");
    let pcurve = cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                cadmpeg_ir::math::Point2::new(0.2, 0.3),
                cadmpeg_ir::math::Point2::new(0.7, 0.6),
            ],
            None,
            false,
        )
        .expect("degree-one pcurve"),
    };
    // The vertices run against the pcurve; the end vertex is 1e-3 mm off
    // the surface image of the pcurve start.
    let vertices = [Point3::new(7.0, 6.0, 0.0), Point3::new(2.0, 3.0, 1.0e-3)];
    let miss = with_test_context(|ctx| {
        super::pcurve_vertex_miss(ctx, &surface, &pcurve, [0.0, 1.0], vertices)
            .expect("evaluate the pcurve")
            .expect("the ends evaluate")
    });
    assert!((miss - 1.0e-3).abs() < 1.0e-12);
}
