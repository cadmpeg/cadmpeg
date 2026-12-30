// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, PlaneSurface};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Vector3;
use std::f64::consts::{FRAC_PI_2, PI};

fn geometry(ellipse: bool) -> CurveGeometry {
    let center = Point3::new(100.0, 200.0, 0.0);
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    CurveGeometry::Solved(if ellipse {
        SolvedCurveGeometry::Ellipse(
            EllipseCurve::try_new(center, axis, reference, 2.0, 1.0).expect("ellipse"),
        )
    } else {
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(center, axis, reference, 2.0).expect("circle"),
        )
    })
}

fn point(angle: f64, ellipse: bool, radial: f64) -> [f64; 3] {
    [
        100.0 + 2.0 * radial * angle.cos(),
        200.0 + if ellipse { radial } else { 2.0 * radial } * angle.sin(),
        0.0,
    ]
}

fn surfaces() -> [Surface; 2] {
    [10, 11].map(|id| {
        Surface::new(
            SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("VisibGeom identity"),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("plane"),
            )),
        )
    })
}

fn record(angles: &[f64], ellipse: bool, radial: f64) -> TwoChartPcurveSamples {
    TwoChartPcurveSamples {
        curve_id: 7,
        faces: [10, 11],
        offset: 0,
        samples: angles
            .iter()
            .map(|&a| {
                let [x, y, _] = point(a, ellipse, if a == 0.0 || a == PI { 1.0 } else { radial });
                [[x, y]; 2]
            })
            .collect(),
    }
}

fn range(
    record: &TwoChartPcurveSamples,
    ellipse: bool,
    surfaces: &[Surface],
    reverse: bool,
) -> Option<([f64; 2], Option<LossNote>)> {
    let mut geometry = geometry(ellipse);
    let ends = [point(0.0, ellipse, 1.0), point(PI, ellipse, 1.0)];
    let ends = if reverse { [ends[1], ends[0]] } else { ends };
    crate::decode::with_service_context(|ctx| {
        let result = super::parameter_range(
            ctx,
            &[record],
            &mut geometry,
            (surfaces, &ModelSurfacePositions::new(surfaces)),
            ends,
            &SourceUnitCarriers::default(),
        )?;
        if let Some((range, _)) = &result {
            for (parameter, expected) in range.iter().zip(ends) {
                let actual =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point(ctx, &geometry, *parameter),
                    )?)?
                    .expect("conic point")
                    .get();
                assert!(([actual.x, actual.y, actual.z].into_iter().zip(expected))
                    .all(|(a, b)| (a - b).abs() < 1.0e-9));
            }
        }
        Ok::<_, CodecError>(result)
    })
    .expect("map stored samples")
}

#[test]
fn ordered_charts_use_linear_stored_sample_tolerance_for_circles_and_ellipses() {
    for ellipse in [false, true] {
        let record = record(
            &[0.0, PI / 4.0, FRAC_PI_2, 3.0 * PI / 4.0, PI],
            ellipse,
            1.00002,
        );
        for reverse in [false, true] {
            let (range, loss) =
                range(&record, ellipse, &surfaces(), reverse).expect("ordered upper half");
            assert!((range[1] - range[0] - PI).abs() < 1.0e-9);
            assert!(loss.is_none());
        }
    }
}

#[test]
fn disagreeing_or_unordered_charts_refuse_the_arc() {
    for ellipse in [false, true] {
        let mut path = record(&[0.0, PI / 4.0, FRAC_PI_2, PI], ellipse, 1.0);
        path.samples
            .get_mut(1)
            .expect("interior")
            .get_mut(1)
            .expect("second chart")[1] += 1.0;
        assert!(range(&path, ellipse, &surfaces(), false).is_none());
        let path = record(&[0.0, 3.0 * PI / 4.0, PI / 4.0, PI], ellipse, 1.0);
        assert!(range(&path, ellipse, &surfaces(), false).is_none());
    }
}

#[test]
fn one_admitted_chart_selects_the_arc_with_an_assumption() {
    let path = record(&[0.0, FRAC_PI_2, PI], false, 1.0);
    let (range, loss) = range(&path, false, &surfaces()[..1], false).expect("one chart");
    assert!((range[1] - range[0] - PI).abs() < 1.0e-9);
    assert_eq!(
        loss.expect("assumption").code,
        CreoLossCode::ConicIntervalSingleChart.kind()
    );
}

#[test]
fn one_chart_refuses_missing_interior_and_off_carrier_samples() {
    for path in [
        record(&[0.0, PI], false, 1.0),
        record(&[0.0, FRAC_PI_2, PI], false, 2.0),
    ] {
        assert!(range(&path, false, &surfaces()[..1], false).is_none());
    }
}

#[test]
fn repeated_sample_records_refuse_even_when_they_agree() {
    let path = record(&[0.0, FRAC_PI_2, PI], false, 1.0);
    let surfaces = surfaces();
    let result = crate::decode::with_service_context(|ctx| {
        super::parameter_range(
            ctx,
            &[&path, &path],
            &mut geometry(false),
            (&surfaces, &ModelSurfacePositions::new(&surfaces)),
            [point(0.0, false, 1.0), point(PI, false, 1.0)],
            &SourceUnitCarriers::default(),
        )
    })
    .expect("duplicate records");
    assert!(result.is_none());
}

#[test]
fn stored_order_selects_either_the_short_or_the_long_arc() {
    for (angles, span) in [
        (vec![0.0, PI / 4.0, FRAC_PI_2], FRAC_PI_2),
        (
            vec![0.0, -FRAC_PI_2, -PI, -3.0 * FRAC_PI_2],
            3.0 * FRAC_PI_2,
        ),
    ] {
        let path = record(&angles, false, 1.0);
        let mut conic = geometry(false);
        let surfaces = surfaces();
        let (range, loss) = crate::decode::with_service_context(|ctx| {
            super::parameter_range(
                ctx,
                &[&path],
                &mut conic,
                (&surfaces, &ModelSurfacePositions::new(&surfaces)),
                [point(0.0, false, 1.0), point(FRAC_PI_2, false, 1.0)],
                &SourceUnitCarriers::default(),
            )
        })
        .expect("conic range")
        .expect("one arc selected");
        assert!((range[1] - range[0] - span).abs() < 1.0e-9);
        assert!(loss.is_none());
    }
}
