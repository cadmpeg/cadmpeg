// SPDX-License-Identifier: Apache-2.0

use super::admit;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::CadIr;

fn exact_curve() -> CadIr {
    let mut ir = CadIr::empty();
    let curve = CurveId::mint("test:brep:curve#0").unwrap();
    let poles = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0].map(|t| Point3::new(100.0 * t, 0.0, 0.0));
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                3,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                poles.to_vec(),
                None,
                false,
            )
            .unwrap(),
        )),
        parameter_range: None,
        source_object: None,
    });
    ir.geometry
        .add_procedural_curves(vec![(
            curve,
            ProceduralCurve::new(
                ProceduralCurveId::mint("test:brep:construction#0").unwrap(),
                ProceduralCurveDefinition::Exact {
                    cache: Some(LegacyCache::try_new(0.0).unwrap()),
                },
            ),
        )])
        .unwrap()
        .unwrap();
    ir
}

#[test]
fn unresolved_spring_support_keeps_the_solved_cache_and_support_surface() {
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = exact_curve();
        ir.geometry.surfaces.push(
            json::from_value(cadmpeg_core::json!({
                "id": "test:brep:surface#1",
                "geometry": {"kind": "solved", "value": {"kind": "plane", "origin": {"x":0.0,"y":0.0,"z":0.0},
                    "normal": {"x":0.0,"y":0.0,"z":1.0}, "u_axis":{"x":1.0,"y":0.0,"z":0.0}}}
            }))
            .unwrap(),
        );
        let definition = json::from_value(cadmpeg_core::json!({
            "kind":"spring", "direction":0,
            "layout":{"kind":"cache_first",
                "context":{"sides":[{"surface":"test:brep:surface#1",
                    "pcurve":{"geometry":{"kind":"nurbs", "degree":1,
                        "knots":[0.0,0.0,1.0,1.0], "periodic":false,
                        "poles":{"kind":"polynomial","points":[{"u":4.0,"v":4.0},{"u":6.0,"v":4.0}]}}}},{}],
                    "parameter_range":[0.0,1.0], "discontinuities":[[],[],[]]},
                "form":{"revision":23000,"cache":{"kind":"solved_cache","fit_tolerance":0.0},
                    "support_bounds":[[null,null,null,null],[null,null,null,null]],
                    "solved_range":[null,null],"extension":0}}
        })).unwrap();
        ir.geometry.procedural_curves[0].replace_definition(definition);
        let curves = ir.geometry.curves.clone();
        let surfaces = ir.geometry.surfaces.clone();
        let mut losses = Vec::new();
        admit(ctx, &mut ir, &mut losses).unwrap();
        assert_eq!(ir.geometry.curves, curves);
        assert_eq!(ir.geometry.surfaces, surfaces);
        let ProceduralCurveDefinition::Spring(spring) =
            ir.geometry.procedural_curves[0].definition()
        else {
            panic!("spring construction");
        };
        assert!(spring.support_context().sides()[0].pcurve.is_none());
        assert!(spring.support_context().sides()[0].surface.is_some());
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code.local_code(),
            "geometry.spring-support-pcurve-unresolved"
        );
    });
}

#[test]
fn conic_extrusion_unbound_support_has_one_loss_per_native_pcurve() {
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
    use cadmpeg_ir::geometry::ProceduralCurve;
    use cadmpeg_ir::ids::{ProceduralCurveId, SurfaceId};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::CadIr;

    let pcurve = SupportPcurve::from(PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 1.0)],
            None,
            false,
        )
        .unwrap(),
    });
    for surface_present in [false, true] {
        for pcurve_present in [false, true] {
            let context = IntcurveSupportContext::try_new(
                [
                    IntcurveSupportSide {
                        surface: surface_present
                            .then(|| SurfaceId::mint("test:model:surface#0").unwrap()),
                        pcurve: pcurve_present.then(|| pcurve.clone()),
                    },
                    IntcurveSupportSide {
                        surface: None,
                        pcurve: None,
                    },
                ],
                [0.0, 1.0],
                std::array::from_fn(|_| Vec::new()),
            )
            .unwrap();
            let mut ir = CadIr::empty();
            ir.geometry.procedural_curves.push(ProceduralCurve::new(
                ProceduralCurveId::mint("test:model:construction#0").unwrap(),
                ProceduralCurveDefinition::Intersection {
                    context,
                    asm: None,
                    cache: None,
                },
            ));
            let mut losses = Vec::new();
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            admit(&ctx, &mut ir, &mut losses).unwrap();
            assert_eq!(
                losses.len(),
                usize::from(pcurve_present && !surface_present)
            );
            if let Some(loss) = losses.first() {
                assert_eq!(
                    loss.code,
                    crate::loss::F3dLossCode::ProceduralSupportChartUnresolved.kind()
                );
                assert!(loss.message.contains("support side 0"));
            }
        }
    }
}

fn line_state(end: Point3) -> CadIr {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::ids::{EdgeId, PointId, VertexId};
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
    use cadmpeg_ir::units::FinitePoint3;
    let mut ir = CadIr::empty();
    let curve = CurveId::mint("test:brep:curve#line").unwrap();
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(10.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        )),
        parameter_range: None,
        source_object: None,
    });
    for (key, position) in [(0, Point3::new(8.0, 0.0, 0.0)), (1, end)] {
        let point = PointId::mint(format!("test:brep:point#{key}")).unwrap();
        ir.geometry.points.push(Point::new(
            point.clone(),
            FinitePoint3::new(position).unwrap(),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: VertexId::mint(format!("test:brep:vertex#{key}")).unwrap(),
            point,
            tolerance: None,
        });
    }
    ir.geometry.edges.push(Edge {
        id: EdgeId::mint("test:brep:edge#line").unwrap(),
        carrier: EdgeCarrier::new(Some(curve), Some([-2.0, 4.0])).unwrap(),
        ends: Some(EdgeEnds::new(
            ir.geometry.vertices[0].id.clone(),
            ir.geometry.vertices[1].id.clone(),
        )),
        tolerance: None,
    });
    ir
}

#[test]
fn moved_vertex_supersedes_inherited_line_endpoint_parameter() {
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = line_state(Point3::new(17.0, 0.0, 0.0));
        let vertices = ir.geometry.vertices.clone();
        let mut losses = Vec::new();
        let count = admit(ctx, &mut ir, &mut losses).unwrap();
        assert_eq!(count, 1);
        assert_eq!(
            ir.geometry.edges[0].param_range().unwrap().get(),
            [-2.0, 7.0]
        );
        assert_eq!(ir.geometry.vertices, vertices);
        assert!(losses.is_empty());
        let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
        super::record_projected(&mut coverage, count);
        assert_eq!(coverage["geometry.line-edge-endpoints-projected"], 1);
    });
}

#[test]
fn agreeing_line_range_and_in_tolerance_range_are_unchanged() {
    crate::test_support::with_decode_context(|ctx| {
        for (position, tolerance) in [
            (14.0, None),
            (17.0, cadmpeg_ir::scalar::PositiveLength::new(4.0)),
        ] {
            let mut ir = line_state(Point3::new(position, 0.0, 0.0));
            ir.geometry.edges[0].tolerance = tolerance;
            let expected = ir.geometry.clone();
            let mut losses = Vec::new();
            assert_eq!(admit(ctx, &mut ir, &mut losses).unwrap(), 0);
            assert_eq!(ir.geometry, expected);
            assert!(losses.is_empty());
        }
    });
}

#[test]
fn off_line_vertex_past_the_stored_end_takes_its_projection_and_reports() {
    crate::test_support::with_decode_context(|ctx| {
        // The end vertex lies 1 off the line and 6 past the stored end: the
        // stored point misses it by more than twice its distance from the line.
        let mut ir = line_state(Point3::new(20.0, 1.0, 0.0));
        let vertices = ir.geometry.vertices.clone();
        let mut losses = Vec::new();
        assert_eq!(admit(ctx, &mut ir, &mut losses).unwrap(), 1);
        assert_eq!(
            ir.geometry.edges[0].param_range().unwrap().get(),
            [-2.0, 10.0]
        );
        assert_eq!(ir.geometry.vertices, vertices);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}");
        };
        assert_eq!(loss.code.local_code(), "geometry.line-endpoint-off-carrier");
        assert!(
            loss.message
                .ends_with("its parameter is its vertex's projection onto the line"),
            "{}",
            loss.message
        );
    });
}

#[test]
fn off_line_vertex_near_the_stored_end_keeps_the_stored_range_and_reports() {
    crate::test_support::with_decode_context(|ctx| {
        // The end vertex lies 2 off the line and 3 past the stored end: the
        // stored point misses it by less than twice its distance from the line.
        let mut ir = line_state(Point3::new(17.0, 2.0, 0.0));
        let expected = ir.geometry.clone();
        let mut losses = Vec::new();
        assert_eq!(admit(ctx, &mut ir, &mut losses).unwrap(), 0);
        assert_eq!(ir.geometry, expected);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}");
        };
        assert_eq!(loss.code.local_code(), "geometry.line-endpoint-off-carrier");
        assert!(
            loss.message.ends_with("its stored parameter is retained"),
            "{}",
            loss.message
        );
    });
}

#[test]
fn projection_that_would_unorder_the_range_keeps_the_stored_range_and_reports() {
    crate::test_support::with_decode_context(|ctx| {
        // The end vertex projects before the stored start.
        let mut ir = line_state(Point3::new(5.0, 2.0, 0.0));
        let expected = ir.geometry.clone();
        let mut losses = Vec::new();
        assert_eq!(admit(ctx, &mut ir, &mut losses).unwrap(), 0);
        assert_eq!(ir.geometry, expected);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}");
        };
        assert_eq!(loss.code.local_code(), "geometry.line-endpoint-off-carrier");
        assert!(
            loss.message.ends_with("its stored parameter is retained"),
            "{}",
            loss.message
        );
    });
}

#[test]
fn non_line_carrier_keeps_stored_range() {
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = line_state(Point3::new(17.0, 0.0, 0.0));
        ir.geometry.curves[0].geometry = exact_curve().geometry.curves.remove(0).geometry;
        let expected = ir.geometry.clone();
        let mut losses = Vec::new();
        assert_eq!(admit(ctx, &mut ir, &mut losses).unwrap(), 0);
        assert_eq!(ir.geometry, expected);
        assert!(losses.is_empty());
    });
}
