// SPDX-License-Identifier: Apache-2.0

use crate::decode::source_carriers::SourceUnitCarriers;
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point3;

const ENDPOINTS: [[f64; 2]; 2] = [[0.0, 0.0], [1.0, 0.0]];
const POINTS: [[f64; 3]; 2] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];

const DEGREE: u32 = 16;

fn plane() -> SurfaceGeometry {
    let poles = DEGREE + 1;
    let mut knots = vec![0.0; 17];
    knots.extend(vec![1.0; 17]);
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(DEGREE, knots.clone(), false),
            NurbsSurfaceAxis::new(DEGREE, knots, false),
            NurbsSurfaceLanes::new(
                (0..poles)
                    .map(|u| {
                        (0..poles)
                            .map(|v| {
                                Point3::new(
                                    f64::from(u) / f64::from(DEGREE),
                                    f64::from(v) / f64::from(DEGREE),
                                    0.0,
                                )
                            })
                            .collect()
                    })
                    .collect(),
                None,
            ),
            false,
        )
        .expect("degree-16 plane"),
    ))
}

#[test]
fn native_midpoint_evaluates_a_degree_sixteen_plane() {
    assert_eq!(
        crate::decode::with_service_context(|ctx| {
            super::native_pcurve_midpoint(ctx, &plane(), ENDPOINTS, POINTS)
        })
        .expect("service"),
        Some([0.5, 0.0, 0.0])
    );
}

fn upper_semicircle_range(chart_points: &[[f64; 2]]) -> [f64; 2] {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, PlaneSurface};
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::Vector3;

    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane"),
    ));
    let surfaces = [10_u32, 11].map(|face| {
        Surface::new(
            SurfaceId::mint(format!("creo:visibgeom:surface#{face}")).expect("surface identity"),
            plane.clone(),
        )
    });
    let record = crate::curve::TwoChartPcurveSamples {
        curve_id: 7,
        faces: [10, 11],
        samples: chart_points.iter().map(|&point| [point; 2]).collect(),
        offset: 0,
    };
    let mut geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("circle"),
    ));
    let points = [[2.0, 0.0, 0.0], [-2.0, 0.0, 0.0]];
    crate::decode::with_service_context(|ctx| {
        super::sampled_pcurve_periodic_conic_parameter_range(
            ctx,
            &[&record],
            &mut geometry,
            (&surfaces, &super::ModelSurfacePositions::new(&surfaces)),
            points,
            &SourceUnitCarriers::default(),
        )
    })
    .expect("sampled conic range")
    .expect("upper semicircle range")
}

#[test]
fn sampled_periodic_conic_range_accepts_a_non_midpoint_interior_sample() {
    let range =
        upper_semicircle_range(&[[2.0, 0.0], [0.0, 2.0], [-1.0, 3.0_f64.sqrt()], [-2.0, 0.0]]);
    assert!(range[0].abs() < 1.0e-9);
    assert!((range[1] - std::f64::consts::PI).abs() < 1.0e-9);
}

#[test]
fn sampled_periodic_conic_range_accepts_single_available_face() {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, PlaneSurface};
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::Vector3;

    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane"),
    ));
    let surfaces = [Surface::new(
        SurfaceId::mint("creo:visibgeom:surface#10").expect("surface identity"),
        plane,
    )];
    let record = crate::curve::TwoChartPcurveSamples {
        curve_id: 7,
        faces: [10, 11],
        samples: [[2.0, 0.0], [0.0, 2.0], [-2.0, 0.0]]
            .iter()
            .map(|&point| [point; 2])
            .collect(),
        offset: 0,
    };
    let mut geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("circle"),
    ));
    let points = [[2.0, 0.0, 0.0], [-2.0, 0.0, 0.0]];
    let range = crate::decode::with_service_context(|ctx| {
        super::sampled_pcurve_periodic_conic_parameter_range(
            ctx,
            &[&record],
            &mut geometry,
            (&surfaces, &super::ModelSurfacePositions::new(&surfaces)),
            points,
            &SourceUnitCarriers::default(),
        )
    })
    .expect("sampled conic range")
    .expect("upper semicircle range from single face");
    assert!(range[0].abs() < 1.0e-9);
    assert!((range[1] - std::f64::consts::PI).abs() < 1.0e-9);
}
