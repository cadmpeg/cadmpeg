// SPDX-License-Identifier: Apache-2.0
use crate::reader::geometry::{
    conic_irreducible_offset, edge_parameter_range, infer_edge_parameter_ranges,
    trimmed_curve_parameter_range, trimmed_pcurve_parameterization, unit_scale_radians,
};
use cadmpeg_ir::document::CadIr;

use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::PositiveReal;
use std::collections::BTreeSet;

fn parameter_inference_ir() -> CadIr {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{EdgeId, PointId, VertexId};
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, Point, Vertex};

    let mut ir = CadIr::empty();
    for (number, x) in [(1, 0.0), (2, 1.0)] {
        ir.geometry.points.push(Point::new(
            PointId::from(crate::ids::data(crate::ids::kind!("point"), number)),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(x, 0.0, 0.0)).expect("finite point"),
            None,
        ));
        ir.geometry.vertices.push(Vertex::new(
            VertexId::from(crate::ids::data(crate::ids::kind!("vertex"), number)),
            PointId::from(crate::ids::data(crate::ids::kind!("point"), number)),
        ));
    }
    let curve = CurveId::from(crate::ids::data(crate::ids::kind!("curve"), 3));
    ir.geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                .expect("finite line"),
        )),
    ));
    ir.geometry.edges.push(Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            VertexId::from(crate::ids::data(crate::ids::kind!("vertex"), 1)),
            VertexId::from(crate::ids::data(crate::ids::kind!("vertex"), 2)),
        )),
        ..Edge::new(
            EdgeId::from(crate::ids::data(crate::ids::kind!("edge"), 4)),
            EdgeCarrier::unbounded(Some(curve)),
        )
    });
    ir
}

#[test]
fn streamed_parameter_inference_finds_the_stored_line_endpoints() {
    let mut ir = parameter_inference_ir();
    crate::test_support::with_service_context(b"", |_, ctx| {
        super::super::infer_edge_parameter_ranges(&mut ir, ctx, &mut Vec::new())
            .expect("line interval");
    });
    assert_eq!(
        ir.geometry.edges[0]
            .param_range()
            .expect("inferred interval"),
        [0.0, 1.0]
    );
}

#[test]
fn an_edge_over_a_trimmed_circle_spans_the_trim() {
    use cadmpeg_test_support::arcs::{Arc, ArcCurve};

    for arc in Arc::all().filter(|arc| arc.curve == ArcCurve::Trimmed) {
        let mut ir = arc.wire();
        crate::test_support::with_service_context(b"", |_, ctx| {
            super::super::infer_edge_parameter_ranges(&mut ir, ctx, &mut Vec::new())
                .expect("a circle inverts its vertices");
        });
        let range = ir.geometry.edges[0]
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get);
        if arc.against {
            assert_eq!(range, None, "{arc:?}");
        } else {
            let [start, end] = range.expect("a range on the trimmed curve");
            assert!(start.abs() < 1.0e-12, "{arc:?}: {start}");
            assert!((end - arc.sweep).abs() < 1.0e-12, "{arc:?}: {end}");
        }
    }
}

#[test]
fn periodic_curve_trim_shifts_a_wide_finite_seam_endpoint() {
    let max = f64::MAX;
    let curve = NurbsCurve::from_lanes(
        1,
        vec![-max, -max, max, max],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        None,
        true,
    )
    .expect("wide periodic curve");
    let geometry = SolvedCurveGeometry::Nurbs(curve);
    assert_eq!(
        trimmed_curve_parameter_range(&geometry, max * 0.5, -max, true),
        [max * 0.5, max]
    );
}

#[test]
fn periodic_edge_range_keeps_a_finite_sweep_across_a_wide_seam() {
    let max = f64::MAX;
    let curve = NurbsCurve::from_lanes(
        1,
        vec![-max, -max, max, max],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        None,
        true,
    )
    .expect("wide periodic curve");
    assert_eq!(
        edge_parameter_range(
            SolvedCurveGeometry::Nurbs(curve).period(),
            [max * 0.5, -max],
            false
        ),
        Some([max * 0.5, max])
    );
}

#[test]
fn periodic_pcurve_trim_shifts_a_wide_finite_seam_endpoint() {
    let max = f64::MAX;
    let nurbs = PcurveNurbs::new(
        1,
        vec![-max, -max, max, max],
        PcurveNurbsPoles::Polynomial {
            points: vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        },
        true,
    )
    .expect("wide periodic pcurve");
    let geometry = PcurveGeometry::Nurbs { nurbs };
    assert_eq!(
        trimmed_pcurve_parameterization(&geometry, max * 0.5, -max, true),
        ([max * 0.5, max], true)
    );
}

#[test]
fn edge_parameter_range_rejects_reversed_nonperiodic_interval() {
    let line = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    assert_eq!(
        edge_parameter_range(
            line.solved().expect("solved carrier").period(),
            [2.0, 5.0],
            false
        ),
        Some([2.0, 5.0])
    );
    assert_eq!(
        edge_parameter_range(
            line.solved().expect("solved carrier").period(),
            [5.0, 2.0],
            false
        ),
        None
    );
    assert_eq!(
        edge_parameter_range(
            line.solved().expect("solved carrier").period(),
            [2.0, 2.0],
            false
        ),
        None
    );
}

#[test]
fn a_closed_edge_spans_one_period_of_a_periodic_carrier() {
    let circle = SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("finite circle"),
    );
    let tau = std::f64::consts::TAU;
    let range = edge_parameter_range(circle.period(), [1.0, 1.0], true).expect("one period");
    assert!((range[0] - 1.0).abs() < 1.0e-12 && (range[1] - (1.0 + tau)).abs() < 1.0e-12);
    assert_eq!(
        edge_parameter_range(circle.period(), [1.0, 1.0], false),
        None
    );
    let arc = edge_parameter_range(circle.period(), [1.0, 2.0], true).expect("an arc");
    assert!((arc[0] - 1.0).abs() < 1.0e-12 && (arc[1] - 2.0).abs() < 1.0e-12);
    let line = SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("finite line"),
    );
    assert_eq!(edge_parameter_range(line.period(), [2.0, 2.0], true), None);
}

#[test]
fn edge_parameter_range_normalizes_periodic_interval_in_constant_time() {
    let circle = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .unwrap(),
    ));
    let parameters = [
        1.5 + 20_000.0 * std::f64::consts::TAU,
        0.5 - 20_000.0 * std::f64::consts::TAU,
    ];
    let range = edge_parameter_range(
        circle.solved().expect("solved carrier").period(),
        parameters,
        false,
    )
    .expect("periodic interval");
    assert!((range[0] - 1.5).abs() < 1.0e-10);
    assert!((range[1] - (0.5 + std::f64::consts::TAU)).abs() < 1.0e-10);
}

#[test]
fn periodic_edge_range_reduces_finite_endpoints_separately_when_difference_overflows() {
    let circle = SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("finite circle"),
    );
    let range = edge_parameter_range(circle.period(), [-f64::MAX, f64::MAX], false)
        .expect("finite cyclic sweep");
    assert!(range[0].is_finite() && range[1].is_finite());
    assert!(range[1] > range[0]);
    assert!(range[1] - range[0] < std::f64::consts::TAU);
}

#[track_caller]
fn assert_radian_scales(source: &[u8], scales: [(u64, f64); 2]) {
    crate::test_support::with_service_context(b"", |_, ctx| {
        let (exchange, _) =
            crate::test_support::with_service_context(source, crate::parse::parse_inner)
                .expect("parse plane-angle units");
        let mut active = BTreeSet::new();
        for (id, radians) in scales {
            assert_eq!(
                unit_scale_radians(id, &exchange, &mut active, ctx)
                    .expect("unit scale evaluation")
                    .map(PositiveReal::get),
                Some(radians),
                "#{id}"
            );
            assert!(active.is_empty(), "#{id}");
        }
    });
}

#[test]
fn prefixed_plane_angle_units_scale_to_radians() {
    assert_radian_scales(
        b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;\
#1=(NAMED_UNIT(*) SI_UNIT(.MILLI.,.RADIAN.));\
#2=(NAMED_UNIT(*) SI_UNIT($,.RADIAN.));\
ENDSEC;END-ISO-10303-21;",
        [(1, 1.0e-3), (2, 1.0)],
    );
}

#[test]
fn conversion_based_plane_angle_units_multiply_prefixed_base_scales() {
    assert_radian_scales(
        b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;\
#1=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT(.MILLI.,.RADIAN.));\
#2=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(2.),#1);\
#3=(CONVERSION_BASED_UNIT('two milli-radians',#2) NAMED_UNIT(*) PLANE_ANGLE_UNIT());\
#4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\
#5=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(2.),#4);\
#6=(CONVERSION_BASED_UNIT('two radians',#5) NAMED_UNIT(*) PLANE_ANGLE_UNIT());\
ENDSEC;END-ISO-10303-21;",
        [(3, 2.0e-3), (6, 2.0)],
    );
}

#[test]
fn numerical_followup_periodic_edge_preserves_small_domain_phase() {
    use cadmpeg_ir::geometry::{nurbs::NurbsCurve, SolvedCurveGeometry};
    use cadmpeg_ir::math::Point3;
    for d in [1e-12, 1.0, 1e12] {
        let curve = NurbsCurve::from_lanes(
            1,
            vec![-0.25 * d, 0., 0.25 * d, 0.5 * d, 0.75 * d, d, 1.25 * d],
            vec![
                Point3::new(0., 0., 0.),
                Point3::new(1., 0., 0.),
                Point3::new(1., 1., 0.),
                Point3::new(0., 1., 0.),
                Point3::new(0., 0., 0.),
            ],
            None,
            true,
        )
        .unwrap();
        let range = super::super::edge_parameter_range(
            SolvedCurveGeometry::Nurbs(curve).period(),
            [0.8 * d, 0.9 * d],
            false,
        )
        .unwrap();
        assert!((range[0] / d - 0.8).abs() < 16. * f64::EPSILON);
        assert!((range[1] / d - 0.9).abs() < 16. * f64::EPSILON);
    }
}

#[test]
fn conic_irreducible_offset_is_the_component_no_parameter_can_remove() {
    let circle = solved_circle(
        Point3::new(5.0, 0.0, -2.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(-1.0, 0.0, 0.0),
        1.5,
    );
    let vertex = Point3::new(4.1, -1.2, -2.0025);
    let offset = conic_irreducible_offset(&circle, vertex, 1.0e-5).expect("a vertex off the axis");
    assert!(
        (offset - 2.5e-3).abs() < 1.0e-12,
        "offset {offset:e} is not the axial gap"
    );
    let on_plane = Point3::new(4.1, -1.2, -2.0);
    let flat = conic_irreducible_offset(&circle, on_plane, 1.0e-5).expect("a vertex off the axis");
    assert!(
        flat < 1.0e-12,
        "an on-plane vertex has no irreducible offset: {flat:e}"
    );
}

fn solved_circle(
    center: Point3,
    axis: Vector3,
    ref_direction: Vector3,
    radius: f64,
) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(center, axis, ref_direction, radius)
            .expect("orthonormal frame, finite center, positive radius"),
    )
}

#[test]
fn conic_irreducible_offset_declines_on_the_axis_where_no_angle_exists() {
    let circle = solved_circle(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        2.0,
    );
    assert_eq!(
        conic_irreducible_offset(&circle, Point3::new(0.0, 0.0, 0.0), 1.0e-5),
        None
    );
    assert_eq!(
        conic_irreducible_offset(&circle, Point3::new(0.0, 0.0, 7.5), 1.0e-5),
        None
    );
    assert_eq!(
        conic_irreducible_offset(&circle, Point3::new(1.0e-9, 0.0, 7.5), 1.0e-5),
        None
    );
    assert!(cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        0.0,
    )
    .is_err());
}

fn off_carrier_edge_ir(axial: f64) -> CadIr {
    use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, Point, Vertex};
    let mut ir = CadIr::empty();
    ir.tolerances.linear =
        cadmpeg_ir::scalar::PositiveLength::new(1.0e-5).expect("positive tolerance");
    ir.geometry.curves.push(Curve::new(
        CurveId::mint("step:test:curve#c0").expect("identity grammar"),
        CurveGeometry::Solved(solved_circle(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.5,
        )),
    ));
    for (id, position) in [
        ("p0", Point3::new(1.5, 0.0, 0.0)),
        ("p1", Point3::new(0.0, 1.5, axial)),
    ] {
        ir.geometry.points.push(Point::new(
            PointId::mint(format!("step:test:point#{id}")).expect("identity grammar"),
            cadmpeg_ir::scalar::FinitePoint3::new(position).expect("finite point"),
            None,
        ));
    }
    for (v, p) in [("v0", "p0"), ("v1", "p1")] {
        ir.geometry.vertices.push(Vertex::new(
            VertexId::mint(format!("step:test:vertex#{v}")).expect("identity grammar"),
            PointId::mint(format!("step:test:point#{p}")).expect("identity grammar"),
        ));
    }
    ir.geometry.edges.push(Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            VertexId::mint("step:test:vertex#v0").expect("identity grammar"),
            VertexId::mint("step:test:vertex#v1").expect("identity grammar"),
        )),
        ..Edge::new(
            EdgeId::mint("step:test:edge#e0").expect("identity grammar"),
            EdgeCarrier::unbounded(Some(
                CurveId::mint("step:test:curve#c0").expect("identity grammar"),
            )),
        )
    });
    ir
}

#[test]
fn infer_edge_parameter_ranges_admits_an_off_carrier_vertex_and_reports_it() {
    let mut ir = off_carrier_edge_ir(2.5e-3);
    let mut losses = Vec::new();
    crate::test_support::with_service_context(b"", |_, ctx| {
        infer_edge_parameter_ranges(&mut ir, ctx, &mut losses).expect("inference");
    });

    let range = ir.geometry.edges[0]
        .param_range()
        .expect("the arc's parameter range is derived from the carrier's closed form");
    assert!(
        (range[0]).abs() < 1.0e-12,
        "start vertex sits at angle 0: {range:?}"
    );
    assert!(
        (range[1] - std::f64::consts::FRAC_PI_2).abs() < 1.0e-9,
        "the quarter arc is recovered: {range:?}"
    );

    assert_eq!(losses.len(), 1, "one edge, one report");
    assert_eq!(
        losses[0].code,
        crate::loss::StepLossCode::EdgeVertexOffCarrier.kind()
    );
    assert!(
        losses[0].message.contains("2.500000e-3"),
        "the MEASURED offset travels with the report: {}",
        losses[0].message
    );
}

#[test]
fn infer_edge_parameter_ranges_gives_an_off_carrier_edge_its_admission_bound() {
    let mut ir = off_carrier_edge_ir(2.5e-3);
    let mut losses = Vec::new();
    crate::test_support::with_service_context(b"", |_, ctx| {
        infer_edge_parameter_ranges(&mut ir, ctx, &mut losses).expect("inference");
    });

    let carried = ir.geometry.edges[0]
        .tolerance
        .expect("an off-carrier edge carries a tolerance")
        .get();
    assert!(
        (carried - (1.0e-5 + 2.5e-3)).abs() < 1.0e-12,
        "the admission bound is the tolerance: {carried:e}"
    );
    assert!(
        losses[0].message.contains("as its tolerance"),
        "the report says the edge carries it: {}",
        losses[0].message
    );
}

#[test]
fn infer_edge_parameter_ranges_keeps_a_wider_stated_tolerance() {
    let mut ir = off_carrier_edge_ir(2.5e-3);
    let stated = cadmpeg_ir::scalar::PositiveLength::new(1.0e-2).expect("positive");
    ir.geometry.edges[0].tolerance = Some(stated);
    let mut losses = Vec::new();
    crate::test_support::with_service_context(b"", |_, ctx| {
        infer_edge_parameter_ranges(&mut ir, ctx, &mut losses).expect("inference");
    });
    assert_eq!(ir.geometry.edges[0].tolerance, Some(stated));
}

#[test]
fn infer_edge_parameter_ranges_reports_nothing_for_ordinary_precision() {
    let mut ir = off_carrier_edge_ir(1.0e-9);
    let mut losses = Vec::new();
    crate::test_support::with_service_context(b"", |_, ctx| {
        infer_edge_parameter_ranges(&mut ir, ctx, &mut losses).expect("inference");
    });
    assert!(ir.geometry.edges[0].param_range().is_some());
    assert_eq!(
        ir.geometry.edges[0].tolerance, None,
        "an edge within the document accuracy is held to it"
    );
    assert!(
        losses.is_empty(),
        "rounding is not a defect: {:?}",
        losses.iter().map(|l| &l.message).collect::<Vec<_>>()
    );
}

#[test]
fn infer_edge_parameter_ranges_honors_vertex_tolerance_and_off_carrier_ellipse() {
    use cadmpeg_ir::geometry::analytic::EllipseCurve;
    use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, Point, Vertex};

    let mut ir = CadIr::empty();
    ir.tolerances.linear =
        cadmpeg_ir::scalar::PositiveLength::new(1.0e-5).expect("positive tolerance");
    ir.geometry.curves.push(Curve::new(
        CurveId::mint("step:test:curve#line0").expect("id"),
        CurveGeometry::Solved(cadmpeg_ir::geometry::SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::new(
                cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("p"),
                cadmpeg_ir::scalar::UnitVector3::new(Vector3::new(1.0, 0.0, 0.0)).expect("d"),
            ),
        )),
    ));
    for (id, position) in [
        ("lp0", Point3::new(0.0, 2.5e-3, 0.0)),
        ("lp1", Point3::new(1.0, 2.5e-3, 0.0)),
    ] {
        ir.geometry.points.push(Point::new(
            PointId::mint(format!("step:test:point#{id}")).expect("id"),
            cadmpeg_ir::scalar::FinitePoint3::new(position).expect("p"),
            None,
        ));
    }
    for (v, p) in [("lv0", "lp0"), ("lv1", "lp1")] {
        ir.geometry.vertices.push(Vertex {
            tolerance: cadmpeg_ir::scalar::PositiveLength::new(5.0e-3),
            ..Vertex::new(
                VertexId::mint(format!("step:test:vertex#{v}")).expect("id"),
                PointId::mint(format!("step:test:point#{p}")).expect("id"),
            )
        });
    }
    ir.geometry.edges.push(Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            VertexId::mint("step:test:vertex#lv0").expect("id"),
            VertexId::mint("step:test:vertex#lv1").expect("id"),
        )),
        ..Edge::new(
            EdgeId::mint("step:test:edge#le0").expect("id"),
            EdgeCarrier::unbounded(Some(CurveId::mint("step:test:curve#line0").expect("id"))),
        )
    });
    let mut losses = Vec::new();
    crate::test_support::with_service_context(b"", |_, ctx| {
        infer_edge_parameter_ranges(&mut ir, ctx, &mut losses).expect("inference");
    });
    assert!(
        ir.geometry.edges[0].param_range().is_some(),
        "vertex tolerance 5e-3 admits a 2.5e-3 off-line vertex"
    );

    let mut eir = CadIr::empty();
    eir.tolerances.linear =
        cadmpeg_ir::scalar::PositiveLength::new(1.0e-5).expect("positive tolerance");
    eir.geometry.curves.push(Curve::new(
        CurveId::mint("step:test:curve#el0").expect("id"),
        CurveGeometry::Solved(cadmpeg_ir::geometry::SolvedCurveGeometry::Ellipse(
            EllipseCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                3.0,
                2.0,
            )
            .expect("ellipse"),
        )),
    ));
    for (id, position) in [
        ("ep0", Point3::new(3.0, 0.0, 0.0)),
        ("ep1", Point3::new(0.0, 2.0, 2.5e-3)),
    ] {
        eir.geometry.points.push(Point::new(
            PointId::mint(format!("step:test:point#{id}")).expect("id"),
            cadmpeg_ir::scalar::FinitePoint3::new(position).expect("p"),
            None,
        ));
    }
    for (v, p) in [("ev0", "ep0"), ("ev1", "ep1")] {
        eir.geometry.vertices.push(Vertex::new(
            VertexId::mint(format!("step:test:vertex#{v}")).expect("id"),
            PointId::mint(format!("step:test:point#{p}")).expect("id"),
        ));
    }
    eir.geometry.edges.push(Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            VertexId::mint("step:test:vertex#ev0").expect("id"),
            VertexId::mint("step:test:vertex#ev1").expect("id"),
        )),
        ..Edge::new(
            EdgeId::mint("step:test:edge#ee0").expect("id"),
            EdgeCarrier::unbounded(Some(CurveId::mint("step:test:curve#el0").expect("id"))),
        )
    });
    let mut elosses = Vec::new();
    crate::test_support::with_service_context(b"", |_, ctx| {
        infer_edge_parameter_ranges(&mut eir, ctx, &mut elosses).expect("inference");
    });
    let erange = eir.geometry.edges[0]
        .param_range()
        .expect("off-carrier ellipse range is inferred");
    assert!((erange[1] - erange[0] - std::f64::consts::FRAC_PI_2).abs() < 1.0e-9);

    // Off-carrier Line also uses the shared analytic fallback.
    let mut lir = CadIr::empty();
    lir.tolerances.linear =
        cadmpeg_ir::scalar::PositiveLength::new(1.0e-5).expect("positive tolerance");
    lir.geometry.curves.push(Curve::new(
        CurveId::mint("step:test:curve#ol0").expect("id"),
        CurveGeometry::Solved(cadmpeg_ir::geometry::SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::new(
                cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("p"),
                cadmpeg_ir::scalar::UnitVector3::new(Vector3::new(1.0, 0.0, 0.0)).expect("d"),
            ),
        )),
    ));
    for (id, position) in [
        ("olp0", Point3::new(0.0, 2.5e-3, 0.0)),
        ("olp1", Point3::new(1.0, 2.5e-3, 0.0)),
    ] {
        lir.geometry.points.push(Point::new(
            PointId::mint(format!("step:test:point#{id}")).expect("id"),
            cadmpeg_ir::scalar::FinitePoint3::new(position).expect("p"),
            None,
        ));
    }
    for (v, p) in [("olv0", "olp0"), ("olv1", "olp1")] {
        lir.geometry.vertices.push(Vertex::new(
            VertexId::mint(format!("step:test:vertex#{v}")).expect("id"),
            PointId::mint(format!("step:test:point#{p}")).expect("id"),
        ));
    }
    lir.geometry.edges.push(Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            VertexId::mint("step:test:vertex#olv0").expect("id"),
            VertexId::mint("step:test:vertex#olv1").expect("id"),
        )),
        ..Edge::new(
            EdgeId::mint("step:test:edge#ole0").expect("id"),
            EdgeCarrier::unbounded(Some(CurveId::mint("step:test:curve#ol0").expect("id"))),
        )
    });
    let mut llosses = Vec::new();
    crate::test_support::with_service_context(b"", |_, ctx| {
        infer_edge_parameter_ranges(&mut lir, ctx, &mut llosses).expect("inference");
    });
    let lrange = lir.geometry.edges[0]
        .param_range()
        .expect("off-carrier line range is inferred");
    assert!((lrange[1] - lrange[0] - 1.0).abs() < 1.0e-9);
    assert!(!llosses.is_empty());

    // World-space axis proximity under a scaled Transformed(Circle).
    let scale = cadmpeg_ir::transform::Transform::affine([
        [100.0, 0.0, 0.0, 0.0],
        [0.0, 100.0, 0.0, 0.0],
        [0.0, 0.0, 100.0, 0.0],
    ])
    .expect("scale");
    let placed_circle = SolvedCurveGeometry::Transformed(
        cadmpeg_ir::geometry::PlacedCurve::try_new(
            Box::new(solved_circle(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )),
            scale,
        )
        .expect("placed circle"),
    );
    // World distance 0.005 > 0.001, even though local distance is 0.00005 < 0.001.
    assert!(cadmpeg_ir::eval::edge_range::analytic_fallback_allowed(
        &placed_circle,
        Point3::new(0.005, 0.0, 0.0),
        0.001,
    ));
    assert!(!cadmpeg_ir::eval::edge_range::analytic_fallback_allowed(
        &placed_circle,
        Point3::new(0.0005, 0.0, 0.0),
        0.001,
    ));
}

#[test]
fn infer_edge_parameter_ranges_reports_reversed_nonperiodic_edge() {
    let mut ir = parameter_inference_ir();
    let ends = ir.geometry.edges[0].ends.take().expect("ends");
    ir.geometry.edges[0].ends = Some(cadmpeg_ir::topology::EdgeEnds::new(ends.end, ends.start));
    let mut losses = Vec::new();
    crate::test_support::with_service_context(b"", |_, ctx| {
        infer_edge_parameter_ranges(&mut ir, ctx, &mut losses).expect("inference");
    });
    assert!(ir.geometry.edges[0].param_range().is_none());
    assert!(crate::test_support::has_loss(
        &losses,
        crate::loss::StepLossCode::DecodeWarning.kind(),
        &["non-periodic curve"],
    ));
}
