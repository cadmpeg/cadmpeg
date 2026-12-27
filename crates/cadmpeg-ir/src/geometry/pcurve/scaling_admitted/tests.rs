// SPDX-License-Identifier: Apache-2.0
use super::{
    CodecError, HarmonicPcurve, HyperbolicPcurve, LinePcurve, PcurveGeometry, Point2, Transform2,
};
use crate::geometry::pcurve::{
    CirclePcurve, EllipsePcurve, HyperbolaPcurve, OffsetPcurve, ParabolaPcurve, PcurveNurbs,
    PlacedPcurve, TrimmedPcurve,
};
use crate::test_support::with_depth_limit;

fn nurbs(x: f64, rational: bool) -> PcurveGeometry {
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(x, 1.0); 2],
            rational.then(|| vec![1.0, 2.0]),
            false,
        )
        .expect("curve"),
    }
}

#[test]
fn owned_pcurve_scaling_scales_both_pole_forms() {
    for rational in [false, true] {
        let mut expected = nurbs(1.0, rational);
        expected
            .try_scale_coordinates([2.0, 3.0])
            .expect("reference");
        assert_eq!(
            with_depth_limit(0, |ctx| nurbs(1.0, rational)
                .scaled_coordinates_owned(ctx, [2.0, 3.0]))
            .expect("no copies"),
            Ok(expected)
        );
        assert_eq!(
            with_depth_limit(0, |ctx| nurbs(f64::MAX, rational)
                .scaled_coordinates_owned(ctx, [2.0, 3.0]))
            .expect("borrowed refusal"),
            Err("control_points contains a non-finite point")
        );
    }
}

#[test]
fn owned_pcurve_scaling_refuses_each_wrapper_depth_and_keeps_service_geometry() {
    let wrapped = [
        PcurveGeometry::Trimmed(
            TrimmedPcurve::try_new([0.0, 1.0], true, Box::new(nurbs(1.0, false))).expect("trim"),
        ),
        PcurveGeometry::Offset(
            OffsetPcurve::try_new(2.0, Box::new(nurbs(1.0, false))).expect("offset"),
        ),
        PcurveGeometry::Transformed(
            PlacedPcurve::try_new(Box::new(nurbs(1.0, false)), Transform2::identity())
                .expect("placed"),
        ),
    ];
    for geometry in wrapped {
        assert!(
            matches!(with_depth_limit(0, |ctx| geometry.clone().scaled_coordinates_owned(ctx, [2.0, 2.0])),
            Err(CodecError::ResourceLimit(resource)) if resource.operation == "IR pcurve coordinate scaling nesting")
        );
        let mut expected = geometry.clone();
        expected
            .try_scale_coordinates([2.0, 2.0])
            .expect("reference");
        assert_eq!(
            with_depth_limit(1, |ctx| geometry.scaled_coordinates_owned(ctx, [2.0, 2.0]))
                .expect("no copies"),
            Ok(expected)
        );
    }
}

#[test]
fn owned_pcurve_scaling_preserves_analytic_conversion_and_refusal_order() {
    let p = |u, v| Point2::new(u, v);
    let geometry = [
        PcurveGeometry::Line(LinePcurve::U_AXIS),
        PcurveGeometry::Circle(
            CirclePcurve::try_new(p(1.0, 2.0), p(1.0, 0.0), p(0.0, 1.0), 2.0).expect("circle"),
        ),
        PcurveGeometry::Ellipse(
            EllipsePcurve::try_new(p(1.0, 2.0), p(1.0, 0.0), p(0.0, 1.0), 3.0, 2.0)
                .expect("ellipse"),
        ),
        PcurveGeometry::Parabola(
            ParabolaPcurve::try_new(p(1.0, 2.0), p(1.0, 0.0), p(0.0, 1.0), 2.0).expect("parabola"),
        ),
        PcurveGeometry::Hyperbola(
            HyperbolaPcurve::try_new(p(1.0, 2.0), p(1.0, 0.0), p(0.0, 1.0), 3.0, 2.0)
                .expect("hyperbola"),
        ),
        PcurveGeometry::Harmonic(
            HarmonicPcurve::try_new(p(1.0, 2.0), p(1.0, 0.0), p(0.0, 1.0)).expect("harmonic"),
        ),
        PcurveGeometry::Hyperbolic(
            HyperbolicPcurve::try_new(p(1.0, 2.0), p(1.0, 0.0), p(0.0, 1.0)).expect("hyperbolic"),
        ),
    ];
    for geometry in geometry {
        for scales in [[2.0, 3.0], [2.0, 2.0], [f64::MAX, f64::MAX], [0.0, 0.0]] {
            let mut expected = geometry.clone();
            let expected = expected
                .try_scale_coordinates(scales)
                .map(|()| expected)
                .map_err(|error| error.to_string());
            let actual = with_depth_limit(u64::MAX, |ctx| {
                geometry.clone().scaled_coordinates_owned(ctx, scales)
            })
            .expect("admitted");
            assert_eq!(actual.map_err(str::to_owned), expected);
        }
    }
    for geometry in [
        PcurveGeometry::Offset(
            OffsetPcurve::try_new(f64::MAX, Box::new(PcurveGeometry::Line(LinePcurve::U_AXIS)))
                .expect("offset"),
        ),
        PcurveGeometry::Transformed(
            PlacedPcurve::try_new(
                Box::new(PcurveGeometry::Line(LinePcurve::U_AXIS)),
                Transform2::identity(),
            )
            .expect("placed"),
        ),
    ] {
        for scales in [[2.0, 2.0], [2.0, 3.0], [0.0, 0.0]] {
            let mut expected = geometry.clone();
            let expected = expected
                .try_scale_coordinates(scales)
                .map(|()| expected)
                .map_err(|error| error.to_string());
            let actual = with_depth_limit(u64::MAX, |ctx| {
                geometry.clone().scaled_coordinates_owned(ctx, scales)
            })
            .expect("admitted");
            assert_eq!(actual.map_err(str::to_owned), expected);
        }
    }
}

#[test]
fn polar_pcurve_scaling_scales_axial_coordinates_and_preserves_surface_points() {
    use crate::eval::decode::{pcurve_uv, surface_point_solved};
    use crate::geometry::analytic::{ConeSurface, CylinderSurface};
    use crate::geometry::pcurve::{
        PolarHarmonicPcurve, PolarNurbsPole, PolarPcurveNurbs, SphericalGreatCirclePcurve,
    };
    use crate::geometry::SolvedSurfaceGeometry;
    use crate::math::{Point3, Vector3};
    use crate::scalar::FinitePoint3;
    use crate::scalar::PositiveReal;

    let scale = 10.0;
    let cyl = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(1.0, -2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.5,
        )
        .expect("cylinder"),
    );
    let cone = SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            Point3::new(1.0, -2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.5,
            1.0,
            0.3,
        )
        .expect("cone"),
    );

    let harmonic = PcurveGeometry::PolarHarmonic(
        PolarHarmonicPcurve::try_new(
            Point2::new(0.2, -0.1),
            Point2::new(2.5, 0.0),
            Point2::new(0.0, 2.5),
            1.5,
            -0.75,
            2.25,
        )
        .expect("polar harmonic"),
    );
    let polar_nurbs = |rational: bool| PcurveGeometry::PolarNurbs {
        nurbs: PolarPcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                PolarNurbsPole {
                    radial: Point2::new(2.5, 0.0),
                    axial: -1.25,
                },
                PolarNurbsPole {
                    radial: Point2::new(2.5, 2.5),
                    axial: 0.75,
                },
                PolarNurbsPole {
                    radial: Point2::new(0.0, 2.5),
                    axial: 3.5,
                },
            ],
            rational.then(|| vec![1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0]),
            false,
        )
        .expect("polar nurbs"),
    };
    let trimmed_polar = PcurveGeometry::Trimmed(
        TrimmedPcurve::try_new([0.1, 0.9], true, Box::new(polar_nurbs(true))).expect("trimmed"),
    );
    let great_circle = PcurveGeometry::SphericalGreatCircle(
        SphericalGreatCirclePcurve::try_new(0.25, 1.0, -0.4, 0.7).expect("great circle"),
    );

    with_depth_limit(u64::MAX, |ctx| {
        let cyl_scaled = cyl
            .clone()
            .scaled_owned(ctx, PositiveReal::new(scale).unwrap())
            .expect("scale resource")
            .expect("cylinder scaled");
        let cone_scaled = cone
            .clone()
            .scaled_owned(ctx, PositiveReal::new(scale).unwrap())
            .expect("scale resource")
            .expect("cone scaled");
        for (name, geom, ts) in [
            (
                "harmonic",
                harmonic.clone(),
                vec![0.0, 0.25, 0.7, 1.3, 2.8, 4.5, 6.0],
            ),
            (
                "polar_poly",
                polar_nurbs(false),
                vec![0.0, 0.1, 0.35, 0.5, 0.75, 1.0],
            ),
            (
                "polar_rat",
                polar_nurbs(true),
                vec![0.0, 0.1, 0.35, 0.5, 0.75, 1.0],
            ),
            (
                "trimmed_polar",
                trimmed_polar.clone(),
                vec![0.1, 0.25, 0.5, 0.75, 0.9],
            ),
        ] {
            let scaled = geom
                .clone()
                .scaled_coordinates_owned(ctx, [1.0, scale])
                .expect("resource")
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            for t in ts {
                let uv0 = pcurve_uv(ctx, &geom, t).expect("uv0").get();
                let uv1 = pcurve_uv(ctx, &scaled, t).expect("uv1").get();
                assert!((uv1.u - uv0.u).abs() <= 1.0e-12, "{name} t={t} u");
                assert!((uv1.v - uv0.v * scale).abs() <= 1.0e-11, "{name} t={t} v");
                for (surf0, surf1) in [(&cyl, &cyl_scaled), (&cone, &cone_scaled)] {
                    let p0 = surface_point_solved(ctx, surf0, uv0.u, uv0.v)
                        .expect("p0")
                        .get();
                    let p1 = surface_point_solved(ctx, surf1, uv1.u, uv1.v)
                        .expect("p1")
                        .get();
                    let expected =
                        FinitePoint3::new(Point3::new(p0.x * scale, p0.y * scale, p0.z * scale))
                            .unwrap()
                            .get();
                    assert!(
                        Point3::distance(p1, expected) <= 1.0e-10,
                        "{name} t={t} p0={p0:?} p1={p1:?}"
                    );
                }
            }
            assert!(geom
                .clone()
                .scaled_coordinates_owned(ctx, [scale, scale])
                .expect("resource")
                .is_err());
        }

        // Overflow in axial pole scaling is refused.
        let huge = PcurveGeometry::PolarNurbs {
            nurbs: PolarPcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![
                    PolarNurbsPole {
                        radial: Point2::new(1.0, 0.0),
                        axial: f64::MAX,
                    },
                    PolarNurbsPole {
                        radial: Point2::new(0.0, 1.0),
                        axial: 1.0,
                    },
                ],
                None,
                false,
            )
            .expect("huge"),
        };
        assert!(huge
            .scaled_coordinates_owned(ctx, [1.0, 2.0])
            .expect("resource")
            .is_err());

        // Spherical great circle has only angular coordinates.
        assert_eq!(
            great_circle
                .clone()
                .scaled_coordinates_owned(ctx, [1.0, 1.0])
                .expect("resource"),
            Ok(great_circle.clone())
        );
        for bad in [[1.0, scale], [scale, 1.0], [scale, scale]] {
            assert!(great_circle
                .clone()
                .scaled_coordinates_owned(ctx, bad)
                .expect("resource")
                .is_err());
        }

        // Transformed wrappers around polar bases scale outputs via the affine transform
        // for any finite nonzero coordinate scales.
        let swap = Transform2::affine([[0.0, 1.0, 0.5], [-1.0, 0.0, 1.25]]).expect("swap");
        for basis in [
            harmonic.clone(),
            polar_nurbs(true),
            trimmed_polar.clone(),
            great_circle.clone(),
        ] {
            let placed = PcurveGeometry::Transformed(
                PlacedPcurve::try_new(Box::new(basis), swap).expect("placed"),
            );
            for scales in [[1.0, scale], [scale, 1.0], [2.0, 3.0]] {
                let scaled = placed
                    .clone()
                    .scaled_coordinates_owned(ctx, scales)
                    .expect("resource")
                    .expect("transformed polar scaled");
                for t in [0.1, 0.3, 0.5, 0.7, 0.9] {
                    let uv0 = pcurve_uv(ctx, &placed, t).expect("uv0").get();
                    let uv1 = pcurve_uv(ctx, &scaled, t).expect("uv1").get();
                    assert!((uv1.u - uv0.u * scales[0]).abs() <= 1.0e-11);
                    assert!((uv1.v - uv0.v * scales[1]).abs() <= 1.0e-11);
                }
            }
        }

        // Offset around a polar basis remains refused for non-identity scaling.
        let offset = PcurveGeometry::Offset(
            OffsetPcurve::try_new(0.25, Box::new(polar_nurbs(false))).expect("offset"),
        );
        assert!(offset
            .clone()
            .scaled_coordinates_owned(ctx, [1.0, scale])
            .expect("resource")
            .is_err());
        assert!(offset
            .scaled_coordinates_owned(ctx, [scale, scale])
            .expect("resource")
            .is_err());
    });
}
