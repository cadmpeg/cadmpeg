// SPDX-License-Identifier: Apache-2.0

use crate::entities::composite::bounded_nurbs_for_curve_with_tolerance;
use crate::entities::composite::concatenate_nurbs;
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::Curve;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::ids::EdgeId;
use cadmpeg_ir::ids::PointId;
use cadmpeg_ir::ids::VertexId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::topology::Edge;
use cadmpeg_ir::topology::Point;
use cadmpeg_ir::topology::Vertex;
use cadmpeg_ir::CadIr;

/// A clamped polynomial curve of `degree` with one span along x from `start`.
fn single_span_line(degree: usize, start: f64) -> NurbsCurve {
    let mut knots = vec![0.0; degree + 1];
    knots.extend(vec![1.0; degree + 1]);
    let step = 1.0 / f64::from(u32::try_from(degree).unwrap());
    let points = (0..=u32::try_from(degree).unwrap())
        .map(|index| Point3::new(start + f64::from(index) * step, 0.0, 0.0))
        .collect();
    NurbsCurve::from_lanes(u32::try_from(degree).unwrap(), knots, points, None, false).unwrap()
}

#[test]
fn composite_elevation_over_the_blend_limit_is_refused_by_name() {
    crate::test_support::with_service_context(&[], |decode_ctx| {
        let spans = 64_u32;
        let mut knots = vec![0.0];
        knots.extend((0..=spans).map(f64::from));
        knots.push(f64::from(spans));
        let points = (0..=spans)
            .map(|index| Point3::new(f64::from(index), 0.0, 0.0))
            .collect();
        let low = NurbsCurve::from_lanes(1, knots, points, None, false).unwrap();
        let high = single_span_line(1024, f64::from(spans));

        // 64 spans raised to degree 1024 need 64 * 1025² blends, over 2^26.
        let error = concatenate_nurbs(
            decode_ctx,
            vec![(low, [0.0, f64::from(spans)], ()), (high, [0.0, 1.0], ())],
            Some(0.001),
        )
        .expect_err("the elevation exceeds the blend limit");
        assert!(matches!(
            error,
            crate::entities::composite::CompositeCurveError::ElevationBlendLimit { degree: 1024 }
        ));
        assert!(error.to_string().contains("MAX_BEZIER_BLENDS"));
        assert!(error.non_resource().is_ok());
    });
}

#[test]
fn concatenation_accepts_analytic_arcs_with_ulp_endpoint_rounding() {
    crate::test_support::with_service_context(&[], |decode_ctx| {
        let center = Point3::new(-55.9308, -12.896_865_742_92, 71.124_028_363_8);
        let arc = |axis: Vector3, reference: Vector3, interval: [f64; 2]| {
            SolvedCurveGeometry::Circle(
                CircleCurve::try_new(center, axis, reference, 10.185_400_000_000_001)
                    .expect("a circle"),
            )
            .to_nurbs(interval, 4)
            .expect("an arc of at most one turn")
        };
        let first = arc(
            Vector3::new(1.0, 0.0, -0.0),
            Vector3::new(0.0, 0.999_999_999_999_995_7, 9.334_897_886_982_299e-8),
            [0.0, 3.141_592_560_240_814_3],
        );
        let second = arc(
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            [0.0, 3.141_592_746_938_772],
        );
        assert!(
            first
                .control_points()
                .last()
                .unwrap()
                .distance(second.control_points()[0].get())
                < 0.001
        );
        concatenate_nurbs(
            decode_ctx,
            vec![
                (first, [0.0, 3.141_592_560_240_814_3], ()),
                (second, [0.0, 3.141_592_746_938_772], ()),
            ],
            Some(0.001),
        )
        .expect("carrier lanes pair")
        .expect("analytic arcs with source-valid endpoints should concatenate");
    });
}

#[test]
fn bounded_analytic_carrier_uses_admitted_source_endpoint_witnesses() {
    crate::test_support::with_service_context(&[], |decode_ctx| {
        let curve_id = CurveId::mint("test:model:curve#circle").expect("identity grammar");
        let start_id = PointId::mint("test:model:point#start-point").expect("identity grammar");
        let end_id = PointId::mint("test:model:point#end-point").expect("identity grammar");
        let start_vertex =
            VertexId::mint("test:model:vertex#start-vertex").expect("identity grammar");
        let end_vertex = VertexId::mint("test:model:vertex#end-vertex").expect("identity grammar");
        let center = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let radius = 10.0;
        let interval: [f64; 2] = [0.0, 1.25];
        let start = center.translated(reference, radius);
        let evaluated_end = center
            .translated(reference, radius * interval[1].cos())
            .translated(axis.cross(reference), radius * interval[1].sin());
        let declared_end = evaluated_end.translated(Vector3::new(0.0, 0.0005, 0.0), 1.0);
        let mut ir = CadIr::empty();
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    center, axis, reference, radius,
                )
                .unwrap(),
            )),
            source_object: None,
        });
        ir.geometry.points.extend([
            Point::new(
                start_id.clone(),
                cadmpeg_ir::units::FinitePoint3::new(start).expect("a finite position is a point"),
                None,
            ),
            Point::new(
                end_id.clone(),
                cadmpeg_ir::units::FinitePoint3::new(declared_end)
                    .expect("a finite position is a point"),
                None,
            ),
        ]);
        ir.geometry.vertices.extend([
            Vertex {
                id: start_vertex.clone(),
                point: start_id,
                tolerance: None,
            },
            Vertex {
                id: end_vertex.clone(),
                point: end_id,
                tolerance: None,
            },
        ]);
        ir.geometry.edges.push(Edge {
            id: EdgeId::mint("test:model:edge#edge").expect("identity grammar"),
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id.clone()), Some(interval))
                .unwrap(),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                start_vertex,
                end_vertex,
            )),
            tolerance: None,
        });

        let (carrier, _) =
            bounded_nurbs_for_curve_with_tolerance(&ir, &curve_id, Some(0.001), decode_ctx, None)
                .expect("carrier lanes pair")
                .expect("the source endpoint is inside the declared resolution");
        assert_eq!(carrier.pole_rows().raw_points().first(), Some(&start));
        assert_eq!(carrier.pole_rows().raw_points().last(), Some(&declared_end));
        assert!(bounded_nurbs_for_curve_with_tolerance(
            &ir,
            &curve_id,
            Some(0.0001),
            decode_ctx,
            None,
        )
        .expect("carrier lanes pair")
        .is_none());
    });
}

#[test]
fn audit_regression_join_rescales_weights_without_overflowing_ratio() {
    crate::test_support::with_service_context(&[], |decode_ctx| {
        let segment = |x, weight| {
            NurbsCurve::from_lanes(
                1,
                vec![0., 0., 1., 1.],
                vec![Point3::new(x, 0., 0.), Point3::new(x + 1., 0., 0.)],
                Some(vec![weight, weight]),
                false,
            )
            .unwrap()
        };
        let joined = concatenate_nurbs(
            decode_ctx,
            vec![
                (segment(0., 1e200), [0., 1.], ()),
                (segment(1., 1e-200), [0., 1.], ()),
            ],
            Some(0.),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            joined.nurbs.control_points(),
            vec![
                Point3::new(0., 0., 0.),
                Point3::new(1., 0., 0.),
                Point3::new(2., 0., 0.)
            ]
        );
    });
}
