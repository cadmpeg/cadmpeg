//! Tests for the `sketch_edges` module.

use super::{circle_contains_point, ellipse_contains_point};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::PositiveLength;
use std::collections::HashMap;

const EPS_ON_CURVE: f64 = 1.0e-9;
const EPS_PARAMETER_E12: f64 = 1.0e-12;
const EPS_PARAMETER_E9: f64 = 1.0e-9;
const EPS_ANGLE: f64 = 1.0e-12;

fn length(value: f64) -> PositiveLength {
    PositiveLength::new(value).expect("positive radius")
}

#[test]
fn rejects_analytic_carriers_that_do_not_contain_the_edge_vertex() {
    assert!(!circle_contains_point(
        Point2::new(-35.0, -5.85),
        length(1.25),
        Point2::new(-75.0, -8.85),
        EPS_ON_CURVE,
    ));
    assert!(!ellipse_contains_point(
        Point2::new(-60.0, -150.0),
        0.0,
        length(7.5),
        length(f64::MIN_POSITIVE),
        Point2::new(140.0, -70.5),
        EPS_ON_CURVE,
    ));
}

#[test]
fn accepts_vertices_on_nondegenerate_analytic_carriers() {
    assert!(circle_contains_point(
        Point2::new(2.0, 3.0),
        length(4.0),
        Point2::new(6.0, 3.0),
        EPS_ON_CURVE,
    ));
    assert!(ellipse_contains_point(
        Point2::new(2.0, 3.0),
        0.0,
        length(4.0),
        length(2.0),
        Point2::new(2.0, 5.0),
        EPS_ON_CURVE,
    ));
}

#[test]
fn projected_sketch_nurbs_edge_projects() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Edge, EdgeCarrier};

    let curve_id = CurveId::mint("test:model:entity#curve").expect("curve id");
    let start_vertex = VertexId::mint("test:model:entity#start-vertex").expect("vertex id");
    let end_vertex = VertexId::mint("test:model:entity#end-vertex").expect("vertex id");
    let start_point = PointId::mint("test:model:entity#start-point").expect("point id");
    let end_point = PointId::mint("test:model:entity#end-point").expect("point id");
    let edge = Edge {
        id: EdgeId::mint("test:model:entity#edge").expect("edge id"),
        carrier: EdgeCarrier::unbounded(Some(curve_id.clone())),
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            start_vertex.clone(),
            end_vertex.clone(),
        )),
        tolerance: None,
    };
    let vertices = HashMap::from([(&start_vertex, &start_point), (&end_vertex, &end_point)]);
    let points = HashMap::from([
        (&start_point, Point3::new(0.0, 0.0, 0.0)),
        (&end_point, Point3::new(1.0, 0.0, 0.0)),
    ]);
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            None,
            false,
        )
        .expect("valid curve"),
    ));
    let curves = HashMap::from([(&curve_id, &geometry)]);
    let frame = super::SketchPlaneFrame {
        origin: Point3::new(0.0, 0.0, 0.0),
        u_axis: Vector3::new(1.0, 0.0, 0.0),
        v_axis: Vector3::new(0.0, 1.0, 0.0),
    };
    let (geometry, start_aligned) = super::project_edge(
        &edge,
        &vertices,
        &points,
        &curves,
        frame,
        Some([0.0, 1.0]),
        &mut cadmpeg_parasolid::xt::emitted::lane_refusal::LaneRefusals::new(),
    )
    .expect("the NURBS edge projects");
    assert!(start_aligned);
    assert!(matches!(
        geometry.definition(),
        crate::design_read::sketches::SketchGeometryDefinition::Nurbs { curve }
            if curve.pole_rows().point_at(0).map(cadmpeg_ir::units::FinitePoint2::get)
                == Some(Point2::new(0.0, 0.0))
                && curve.pole_rows().point_at(1).map(cadmpeg_ir::units::FinitePoint2::get)
                    == Some(Point2::new(1.0, 0.0))
    ));
    let swapped = HashMap::from([
        (&start_point, Point3::new(1.0, 0.0, 0.0)),
        (&end_point, Point3::new(0.0, 0.0, 0.0)),
    ]);
    let (_, start_aligned) = super::project_edge(
        &edge,
        &vertices,
        &swapped,
        &curves,
        frame,
        Some([1.0, 0.0]),
        &mut cadmpeg_parasolid::xt::emitted::lane_refusal::LaneRefusals::new(),
    )
    .expect("the NURBS edge projects against swapped vertices");
    assert!(!start_aligned);
}

#[test]
fn a_nurbs_edge_whose_carrier_misses_its_vertices_projects_as_its_chord() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Edge, EdgeCarrier};

    let curve_id = CurveId::mint("test:model:entity#curve").expect("curve id");
    let start_vertex = VertexId::mint("test:model:entity#start-vertex").expect("vertex id");
    let end_vertex = VertexId::mint("test:model:entity#end-vertex").expect("vertex id");
    let start_point = PointId::mint("test:model:entity#start-point").expect("point id");
    let end_point = PointId::mint("test:model:entity#end-point").expect("point id");
    let edge = Edge {
        id: EdgeId::mint("test:model:entity#edge").expect("edge id"),
        carrier: EdgeCarrier::unbounded(Some(curve_id.clone())),
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            start_vertex.clone(),
            end_vertex.clone(),
        )),
        tolerance: None,
    };
    let vertices = HashMap::from([(&start_vertex, &start_point), (&end_vertex, &end_point)]);
    let points = HashMap::from([
        (&start_point, Point3::new(0.0, 0.0, 0.0)),
        (&end_point, Point3::new(1.0, 0.0, 0.0)),
    ]);
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 5.0, 0.0), Point3::new(1.0, 5.0, 0.0)],
            None,
            false,
        )
        .expect("valid curve"),
    ));
    let curves = HashMap::from([(&curve_id, &geometry)]);
    let frame = super::SketchPlaneFrame {
        origin: Point3::new(0.0, 0.0, 0.0),
        u_axis: Vector3::new(1.0, 0.0, 0.0),
        v_axis: Vector3::new(0.0, 1.0, 0.0),
    };
    let (geometry, start_aligned) = super::project_edge(
        &edge,
        &vertices,
        &points,
        &curves,
        frame,
        None,
        &mut cadmpeg_parasolid::xt::emitted::lane_refusal::LaneRefusals::new(),
    )
    .expect("an unusable carrier still projects");
    assert!(start_aligned);
    assert!(matches!(
        geometry.definition(),
        crate::design_read::sketches::SketchGeometryDefinition::Line { start, end }
            if *start == Point2::new(0.0, 0.0) && *end == Point2::new(1.0, 0.0)
    ));
}

#[test]
fn sketch_projection_shares_endpoint_constraint() {
    use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

    let sketch = SketchId::mint("test:model:sketch#shared").expect("valid sketch ID");
    let geometry = SketchGeometry::try_from(SketchGeometryDefinition::Line {
        start: Point2::new(0.0, 0.0),
        end: Point2::new(1.0, 0.0),
    })
    .expect("valid line");
    let entities = [
        SketchEntity::new(
            SketchEntityId::mint("test:model:sketch-entity#first").expect("valid entity ID"),
            sketch.clone(),
            geometry.clone(),
        )
        .with_endpoint_refs(vec!["first".into(), "shared".into()]),
        SketchEntity::new(
            SketchEntityId::mint("test:model:sketch-entity#second").expect("valid entity ID"),
            sketch.clone(),
            geometry,
        )
        .with_endpoint_refs(vec!["shared".into(), "second".into()]),
    ];
    let mut annotations = cadmpeg_ir::annotations::Annotations::default();
    let mut constraints = Vec::new();
    super::project_endpoint_constraints(
        super::EndpointConstraintSource {
            sketch: &sketch,
            entities: &entities,
            block_offset: 0,
            stream_ordinal: 0,
            face_ordinal: 0,
        },
        &mut annotations,
        &mut constraints,
        &mut Vec::new(),
    )
    .expect("project endpoint constraints");
    assert_eq!(constraints.len(), 1);
}

#[test]
fn sketch_projection_states_no_endpoint_locus_of_a_full_circle() {
    use crate::design_read::relations::SketchLocus;
    use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

    let sketch = SketchId::mint("test:model:sketch#circle").expect("valid sketch ID");
    let circle = SketchGeometry::try_from(SketchGeometryDefinition::Circle {
        center: Point2::new(0.0, -3.25),
        radius: cadmpeg_ir::scalar::Length::from(length(3.25)),
    })
    .expect("valid circle");
    let line = |end: f64| {
        SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: Point2::new(0.0, 0.0),
            end: Point2::new(end, 0.0),
        })
        .expect("valid line")
    };
    let entity = |name: &str, geometry, refs: [&str; 2]| {
        SketchEntity::new(
            SketchEntityId::mint(format!("test:model:sketch-entity#{name}")).expect("entity ID"),
            sketch.clone(),
            geometry,
        )
        .with_endpoint_refs(refs.map(str::to_owned).into())
    };
    let project = |entities: &[SketchEntity]| {
        let mut constraints = Vec::new();
        let mut losses = Vec::new();
        super::project_endpoint_constraints(
            super::EndpointConstraintSource {
                sketch: &sketch,
                entities,
                block_offset: 0,
                stream_ordinal: 0,
                face_ordinal: 0,
            },
            &mut cadmpeg_ir::annotations::Annotations::default(),
            &mut constraints,
            &mut losses,
        )
        .expect("project endpoint constraints");
        (constraints, losses)
    };
    let circle_and_line = [
        entity("circle", circle.clone(), ["seam", "seam"]),
        entity("line", line(4.0), ["seam", "tail"]),
    ];
    let (constraints, losses) = project(&circle_and_line);
    assert!(losses.is_empty());
    assert_eq!(constraints.len(), 1);
    assert_eq!(
        constraints[0].definition.kind(),
        &crate::design_read::relations::SketchConstraintDefinitionInput::PointOnObject {
            point: SketchLocus::Start(circle_and_line[1].id().clone()),
            entity: circle_and_line[0].id().clone(),
        }
    );
    let with_second_line = [
        entity("circle", circle.clone(), ["seam", "seam"]),
        entity("first", line(4.0), ["seam", "tail"]),
        entity("second", line(5.0), ["head", "seam"]),
    ];
    let (constraints, losses) = project(&with_second_line);
    assert!(losses.is_empty());
    assert_eq!(constraints.len(), 2);
    let crate::design_read::relations::SketchConstraintDefinitionInput::CoincidentLoci { loci } =
        constraints[0].definition.kind()
    else {
        panic!("a shared endpoint is a coincidence");
    };
    assert_eq!(loci.len(), 2);
    assert!(loci.iter().all(
        |locus| matches!(locus, SketchLocus::Start(_) | SketchLocus::End(_))
            && !locus.entity().as_str().ends_with("circle")
    ));
    let point = SketchGeometry::try_from(SketchGeometryDefinition::Point {
        position: Point2::new(0.0, 0.0),
    })
    .expect("valid point");
    let point_and_line = [
        entity("point", point, ["seam", "seam"]),
        entity("line", line(4.0), ["tail", "seam"]),
    ];
    let (constraints, losses) = project(&point_and_line);
    assert!(losses.is_empty());
    assert_eq!(constraints.len(), 1);
    assert_eq!(
        constraints[0].definition.kind(),
        &crate::design_read::relations::SketchConstraintDefinitionInput::CoincidentLoci {
            loci: vec![
                SketchLocus::Entity(point_and_line[0].id().clone()),
                SketchLocus::End(point_and_line[1].id().clone()),
            ],
        }
    );
    let circles = [
        entity("circle", circle.clone(), ["seam", "seam"]),
        entity("other", circle, ["seam", "seam"]),
    ];
    let (constraints, losses) = project(&circles);
    assert!(constraints.is_empty());
    assert_eq!(losses.len(), 1);
}

#[test]
fn sketch_projection_projects_opaque_curve() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, UnknownId, VertexId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Edge, EdgeCarrier};

    let curve_id = CurveId::mint("test:model:curve#opaque").expect("curve ID");
    let start_vertex = VertexId::mint("test:model:vertex#start").expect("start vertex ID");
    let end_vertex = VertexId::mint("test:model:vertex#end").expect("end vertex ID");
    let start_point = PointId::mint("test:model:point#start").expect("start point ID");
    let end_point = PointId::mint("test:model:point#end").expect("end point ID");
    let edge = Edge {
        id: EdgeId::mint("test:model:edge#opaque").expect("edge ID"),
        carrier: EdgeCarrier::unbounded(Some(curve_id.clone())),
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            start_vertex.clone(),
            end_vertex.clone(),
        )),
        tolerance: None,
    };
    let vertices = HashMap::from([(&start_vertex, &start_point), (&end_vertex, &end_point)]);
    let points = HashMap::from([
        (&start_point, Point3::new(0.0, 0.0, 0.0)),
        (&end_point, Point3::new(1.0, 0.0, 0.0)),
    ]);
    let record = format!("test:model:unknown#{}", "x".repeat(128));
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
        record: Some(UnknownId::mint(record).expect("unknown record ID")),
    });
    let curves = HashMap::from([(&curve_id, &geometry)]);
    let frame = super::SketchPlaneFrame {
        origin: Point3::new(0.0, 0.0, 0.0),
        u_axis: Vector3::new(1.0, 0.0, 0.0),
        v_axis: Vector3::new(0.0, 1.0, 0.0),
    };
    assert!(super::project_edge(
        &edge,
        &vertices,
        &points,
        &curves,
        frame,
        None,
        &mut cadmpeg_parasolid::xt::emitted::lane_refusal::LaneRefusals::new(),
    )
    .is_some());
}

#[test]
fn degree_one_nurbs_parameter_inverts_each_segment() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::math::Point3;

    let curve = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 0.5, 1.0, 1.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
        ],
        None,
        false,
    )
    .expect("valid degree-one curve");
    let parameter =
        super::degree_one_nurbs_parameter(&curve, Point3::new(1.0, 0.25, 0.0), EPS_ON_CURVE)
            .expect("the point is on the second segment");
    assert!((parameter - 0.625).abs() < EPS_PARAMETER_E9);
    assert!(
        super::degree_one_nurbs_parameter(&curve, Point3::new(2.0, 0.0, 0.0), EPS_ON_CURVE)
            .is_none()
    );
}

#[test]
fn a_rational_degree_one_span_inverts_through_its_weights() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::math::Point3;

    // With P0 at the origin, C(t) = 2t·P1 / (1 + t), which is the midpoint
    // when 2t / (1 + t) = 1/2, so t = 1/3.
    let curve = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
        Some(vec![1.0, 2.0]),
        false,
    )
    .expect("valid rational degree-one curve");
    let parameter =
        super::degree_one_nurbs_parameter(&curve, Point3::new(1.0, 0.0, 0.0), EPS_ON_CURVE)
            .expect("the midpoint is on the span");
    assert!((parameter - 1.0 / 3.0).abs() < EPS_PARAMETER_E12);
}

/// A one-vertex edge on the closed square `(0,0) → (1,0) → (1,1) → (0,1) → (0,0)`.
fn closed_square_edge(
    param_range: Option<[f64; 2]>,
) -> (
    cadmpeg_ir::topology::Edge,
    cadmpeg_ir::ids::VertexId,
    cadmpeg_ir::ids::PointId,
    cadmpeg_ir::ids::CurveId,
    cadmpeg_ir::geometry::CurveGeometry,
) {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::topology::{Edge, EdgeCarrier};

    let curve_id = CurveId::mint("test:model:curve#square").expect("curve id");
    let vertex = VertexId::mint("test:model:vertex#corner").expect("vertex id");
    let point = PointId::mint("test:model:point#corner").expect("point id");
    let edge = Edge {
        id: EdgeId::mint("test:model:edge#square").expect("edge id"),
        carrier: EdgeCarrier::new(Some(curve_id.clone()), param_range).expect("edge carrier"),
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            vertex.clone(),
            vertex.clone(),
        )),
        tolerance: None,
    };
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(0.0, 0.0, 0.0),
            ],
            None,
            false,
        )
        .expect("valid closed square"),
    ));
    (edge, vertex, point, curve_id, geometry)
}

#[test]
fn a_one_vertex_edge_keeps_its_whole_carrier_when_its_range_does_not_clamp() {
    use cadmpeg_ir::math::{Point3, Vector3};

    let (edge, vertex, point, curve_id, geometry) = closed_square_edge(Some([5.0, 6.0]));
    let vertices = HashMap::from([(&vertex, &point)]);
    let points = HashMap::from([(&point, Point3::new(0.0, 0.0, 0.0))]);
    let curves = HashMap::from([(&curve_id, &geometry)]);
    let frame = super::SketchPlaneFrame {
        origin: Point3::new(0.0, 0.0, 0.0),
        u_axis: Vector3::new(1.0, 0.0, 0.0),
        v_axis: Vector3::new(0.0, 1.0, 0.0),
    };
    let (geometry, _) = super::project_edge(
        &edge,
        &vertices,
        &points,
        &curves,
        frame,
        Some([5.0, 6.0]),
        &mut cadmpeg_parasolid::xt::emitted::lane_refusal::LaneRefusals::new(),
    )
    .expect("the closed edge projects");
    let crate::design_read::sketches::SketchGeometryDefinition::Nurbs { curve } =
        geometry.definition()
    else {
        panic!("the closed edge keeps its carrier");
    };
    assert_eq!(curve.control_points().len(), 5);
}

#[test]
fn a_circle_turning_clockwise_in_the_sketch_projects_a_negative_sweep() {
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Edge, EdgeCarrier};

    // About axis -z from reference +x, parameter π/2 is at -y: in the sketch
    // plane the arc turns clockwise from (1, 0) to (0, -1).
    let curve_id = CurveId::mint("test:model:curve#circle").expect("curve id");
    let start_vertex = VertexId::mint("test:model:vertex#start").expect("vertex id");
    let end_vertex = VertexId::mint("test:model:vertex#end").expect("vertex id");
    let start_point = PointId::mint("test:model:point#start").expect("point id");
    let end_point = PointId::mint("test:model:point#end").expect("point id");
    let edge = Edge {
        id: EdgeId::mint("test:model:edge#arc").expect("edge id"),
        carrier: EdgeCarrier::new(
            Some(curve_id.clone()),
            Some([0.0, std::f64::consts::FRAC_PI_2]),
        )
        .expect("edge carrier"),
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            start_vertex.clone(),
            end_vertex.clone(),
        )),
        tolerance: None,
    };
    let vertices = HashMap::from([(&start_vertex, &start_point), (&end_vertex, &end_point)]);
    let points = HashMap::from([
        (&start_point, Point3::new(1.0, 0.0, 0.0)),
        (&end_point, Point3::new(0.0, -1.0, 0.0)),
    ]);
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("valid circle"),
    ));
    let curves = HashMap::from([(&curve_id, &geometry)]);
    let frame = super::SketchPlaneFrame {
        origin: Point3::new(0.0, 0.0, 0.0),
        u_axis: Vector3::new(1.0, 0.0, 0.0),
        v_axis: Vector3::new(0.0, 1.0, 0.0),
    };
    let (geometry, start_aligned) = super::project_edge(
        &edge,
        &vertices,
        &points,
        &curves,
        frame,
        None,
        &mut cadmpeg_parasolid::xt::emitted::lane_refusal::LaneRefusals::new(),
    )
    .expect("the arc projects");
    let crate::design_read::sketches::SketchGeometryDefinition::Arc {
        start_angle,
        end_angle,
        ..
    } = geometry.definition()
    else {
        panic!("the edge is an arc");
    };
    assert!(!start_aligned);
    assert!((start_angle.get() + std::f64::consts::FRAC_PI_2).abs() < EPS_ANGLE);
    assert!(end_angle.get().abs() < EPS_ANGLE);
    assert!(end_angle.get() > start_angle.get());
}

#[test]
fn projected_handedness_follows_the_carrier_axis_sign() {
    use cadmpeg_ir::math::Vector3;

    let u_axis = Vector3::new(1.0, 0.0, 0.0);
    let v_axis = Vector3::new(0.0, 1.0, 0.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    assert!(
        super::projected_handedness(Vector3::new(0.0, 0.0, 1.0), reference, u_axis, v_axis) > 0.0
    );
    assert!(
        super::projected_handedness(Vector3::new(0.0, 0.0, -1.0), reference, u_axis, v_axis) < 0.0
    );
}

#[test]
fn a_cubic_edge_trims_to_its_interior_vertices() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Edge, EdgeCarrier};

    let curve_id = CurveId::mint("test:model:curve#cubic").expect("curve id");
    let start_vertex = VertexId::mint("test:model:vertex#start").expect("vertex id");
    let end_vertex = VertexId::mint("test:model:vertex#end").expect("vertex id");
    let start_point = PointId::mint("test:model:point#start").expect("point id");
    let end_point = PointId::mint("test:model:point#end").expect("point id");
    let edge = Edge {
        id: EdgeId::mint("test:model:edge#cubic").expect("edge id"),
        carrier: EdgeCarrier::unbounded(Some(curve_id.clone())),
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            start_vertex.clone(),
            end_vertex.clone(),
        )),
        tolerance: None,
    };
    let vertices = HashMap::from([(&start_vertex, &start_point), (&end_vertex, &end_point)]);
    let start_position = Point3::new(0.75, 0.0, 0.0);
    let end_position = Point3::new(2.25, 0.0, 0.0);
    let points = HashMap::from([(&start_point, start_position), (&end_point, end_position)]);
    let curve = NurbsCurve::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(3.0, 0.0, 0.0),
        ],
        None,
        false,
    )
    .expect("valid cubic curve");
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
    let curves = HashMap::from([(&curve_id, &geometry)]);
    let vertex_tolerances = HashMap::from([(&start_vertex, None), (&end_vertex, None)]);
    let context = cadmpeg_core::decode::test_support::service_decode_context();
    let range = super::nurbs_edge_trim_range(
        &context,
        &edge,
        &vertices,
        &vertex_tolerances,
        &points,
        &curves,
    )
    .expect("trim range")
    .expect("both vertices invert");
    assert!((range[0] - 0.25).abs() < EPS_PARAMETER_E9);
    assert!((range[1] - 0.75).abs() < EPS_PARAMETER_E9);
    let frame = super::SketchPlaneFrame {
        origin: Point3::new(0.0, 0.0, 0.0),
        u_axis: Vector3::new(1.0, 0.0, 0.0),
        v_axis: Vector3::new(0.0, 1.0, 0.0),
    };
    let (geometry, start_aligned) = super::project_edge(
        &edge,
        &vertices,
        &points,
        &curves,
        frame,
        Some(range),
        &mut cadmpeg_parasolid::xt::emitted::lane_refusal::LaneRefusals::new(),
    )
    .expect("the cubic edge projects");
    assert!(start_aligned);
    let crate::design_read::sketches::SketchGeometryDefinition::Nurbs { curve } =
        geometry.definition()
    else {
        panic!("the trimmed edge is a NURBS");
    };
    let poles = curve.control_points();
    assert!((poles[0].get().u - 0.75).abs() < EPS_PARAMETER_E9);
    assert!((poles[poles.len() - 1].get().u - 2.25).abs() < EPS_PARAMETER_E9);
}

/// One planar edge between `start` and `end` on `geometry`, with its stored
/// range and tolerance, projected onto the XY plane.
fn project_planar_edge(
    geometry: &cadmpeg_ir::geometry::CurveGeometry,
    [start, end]: [cadmpeg_ir::math::Point3; 2],
    param_range: Option<[f64; 2]>,
    tolerance: Option<f64>,
) -> Option<crate::design_read::sketches::SketchGeometry> {
    use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Edge, EdgeCarrier};

    let curve_id = CurveId::mint("test:model:curve#planar").expect("curve id");
    let start_vertex = VertexId::mint("test:model:vertex#start").expect("vertex id");
    let end_vertex = VertexId::mint("test:model:vertex#end").expect("vertex id");
    let start_point = PointId::mint("test:model:point#start").expect("point id");
    let end_point = PointId::mint("test:model:point#end").expect("point id");
    let edge = Edge {
        id: EdgeId::mint("test:model:edge#planar").expect("edge id"),
        carrier: EdgeCarrier::new(Some(curve_id.clone()), param_range).expect("edge carrier"),
        ends: Some(cadmpeg_ir::topology::EdgeEnds {
            start: start_vertex.clone(),
            end: end_vertex.clone(),
        }),
        tolerance: tolerance
            .map(|value| cadmpeg_ir::scalar::PositiveLength::new(value).expect("positive")),
    };
    let vertices = HashMap::from([(&start_vertex, &start_point), (&end_vertex, &end_point)]);
    let points = HashMap::from([(&start_point, start), (&end_point, end)]);
    let curves = HashMap::from([(&curve_id, geometry)]);
    let frame = super::SketchPlaneFrame {
        origin: Point3::new(0.0, 0.0, 0.0),
        u_axis: Vector3::new(1.0, 0.0, 0.0),
        v_axis: Vector3::new(0.0, 1.0, 0.0),
    };
    super::project_edge(
        &edge,
        &vertices,
        &points,
        &curves,
        frame,
        None,
        &mut cadmpeg_parasolid::xt::emitted::lane_refusal::LaneRefusals::new(),
    )
    .map(|(geometry, _)| geometry)
}

#[test]
fn a_tolerant_ellipse_edge_is_bounded_at_its_vertices() {
    use cadmpeg_ir::geometry::analytic::EllipseCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};

    let ellipse = EllipseCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        2.0,
        1.0,
    )
    .expect("valid ellipse");
    // The stored range starts at 0, but the start vertex lies at parameter
    // 1e-4, within the edge tolerance of the range end.
    let start_parameter: f64 = 1.0e-4;
    let end_parameter = std::f64::consts::FRAC_PI_2;
    let vertex = |t: f64| Point3::new(2.0 * t.cos(), t.sin(), 0.0);
    let geometry = project_planar_edge(
        &CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)),
        [vertex(start_parameter), vertex(end_parameter)],
        Some([0.0, end_parameter]),
        Some(1.0e-3),
    )
    .expect("the ellipse edge projects");
    let crate::design_read::sketches::SketchGeometryDefinition::Ellipse {
        bounds: Some([start, end]),
        ..
    } = geometry.definition()
    else {
        panic!("the edge is a bounded ellipse");
    };
    assert!((start.get() - start_parameter).abs() < 1.0e-12);
    assert!((end.get() - end_parameter).abs() < 1.0e-12);
}

#[test]
fn a_tolerant_arc_edge_ends_at_its_end_vertex() {
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};

    let circle = CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .expect("valid circle");
    let end_parameter: f64 = std::f64::consts::FRAC_PI_2 - 1.0e-4;
    let geometry = project_planar_edge(
        &CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        [
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(end_parameter.cos(), end_parameter.sin(), 0.0),
        ],
        Some([0.0, std::f64::consts::FRAC_PI_2]),
        Some(1.0e-3),
    )
    .expect("the arc edge projects");
    let crate::design_read::sketches::SketchGeometryDefinition::Arc { end_angle, .. } =
        geometry.definition()
    else {
        panic!("the edge is an arc");
    };
    assert!((end_angle.get() - end_parameter).abs() < 1.0e-12);
}

#[test]
fn an_edge_stating_a_tolerance_finer_than_the_projection_projects() {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};

    let line = LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
        .expect("valid line");
    let geometry = project_planar_edge(
        &CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        [Point3::new(0.0, 0.0, 0.0), Point3::new(3.0, 0.0, 0.0)],
        Some([0.0, 3.0]),
        Some(6.0e-15),
    )
    .expect("the line edge projects");
    assert!(matches!(
        geometry.definition(),
        crate::design_read::sketches::SketchGeometryDefinition::Line { .. }
    ));
}

#[test]
fn a_ring_edge_circle_takes_the_shared_point_on_its_curve() {
    use crate::design_read::relations::{SketchConstraintDefinitionInput, SketchLocus};
    use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

    let sketch = SketchId::mint("synthetic:test:id#ring-sketch").unwrap();
    let entity = |id: &str, definition, refs: [&str; 2]| {
        SketchEntity::new(
            SketchEntityId::mint(id).unwrap(),
            sketch.clone(),
            SketchGeometry::try_from(definition).unwrap(),
        )
        .with_endpoint_refs(refs.map(str::to_owned).into())
    };
    let arc = |start: f64, end: f64| SketchGeometryDefinition::Arc {
        center: Point2::new(0.0, 0.0),
        radius: cadmpeg_ir::scalar::Length::new(5.0).unwrap(),
        start_angle: cadmpeg_ir::scalar::Angle::new(start).unwrap(),
        end_angle: cadmpeg_ir::scalar::Angle::new(end).unwrap(),
    };
    let entities = [
        entity("synthetic:test:id#first", arc(0.0, 1.0), ["p0", "p1"]),
        entity("synthetic:test:id#second", arc(1.0, 2.0), ["p1", "p2"]),
        entity(
            "synthetic:test:id#ring",
            SketchGeometryDefinition::Circle {
                center: Point2::new(5.0 * 1.0_f64.cos() + 1.0, 5.0 * 1.0_f64.sin()),
                radius: cadmpeg_ir::scalar::Length::new(1.0).unwrap(),
            },
            ["p1", "p1"],
        ),
    ];
    let mut annotations = cadmpeg_ir::annotations::Annotations::default();
    let mut constraints = Vec::new();
    let mut losses = Vec::new();
    super::project_endpoint_constraints(
        super::EndpointConstraintSource {
            sketch: &sketch,
            entities: &entities,
            block_offset: 0,
            stream_ordinal: 0,
            face_ordinal: 0,
        },
        &mut annotations,
        &mut constraints,
        &mut losses,
    )
    .expect("project endpoint constraints");
    assert!(losses.is_empty());
    assert_eq!(constraints.len(), 2);
    let SketchConstraintDefinitionInput::CoincidentLoci { loci } = constraints[0].definition.kind()
    else {
        panic!("the shared endpoint is a coincidence");
    };
    assert_eq!(
        loci,
        &[
            SketchLocus::End(SketchEntityId::mint("synthetic:test:id#first").unwrap()),
            SketchLocus::Start(SketchEntityId::mint("synthetic:test:id#second").unwrap()),
        ]
    );
    assert_eq!(
        constraints[1].definition.kind(),
        &SketchConstraintDefinitionInput::PointOnObject {
            point: SketchLocus::End(SketchEntityId::mint("synthetic:test:id#first").unwrap()),
            entity: SketchEntityId::mint("synthetic:test:id#ring").unwrap(),
        }
    );
}

#[test]
fn an_unparameterized_arc_crossing_pi_and_negative_axis_projects_ccw() {
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Edge, EdgeCarrier};

    let curve_id = CurveId::mint("test:model:curve#arc").expect("curve id");
    let start_vertex = VertexId::mint("test:model:vertex#start").expect("start vertex id");
    let end_vertex = VertexId::mint("test:model:vertex#end").expect("end vertex id");
    let start_point = PointId::mint("test:model:point#start").expect("start point id");
    let end_point = PointId::mint("test:model:point#end").expect("end point id");
    let edge = Edge {
        id: EdgeId::mint("test:model:edge#arc").expect("edge id"),
        carrier: EdgeCarrier::unbounded(Some(curve_id.clone())),
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            start_vertex.clone(),
            end_vertex.clone(),
        )),
        tolerance: None,
    };
    let a = 2.5_f64;
    let b = -2.5_f64;
    let pt_a = Point3::new(a.cos(), a.sin(), 0.0);
    let pt_b = Point3::new(b.cos(), b.sin(), 0.0);
    let frame = super::SketchPlaneFrame {
        origin: Point3::new(0.0, 0.0, 0.0),
        u_axis: Vector3::new(1.0, 0.0, 0.0),
        v_axis: Vector3::new(0.0, 1.0, 0.0),
    };

    // Case 1: +z carrier axis, CCW from +2.5 to -2.5 crosses +-pi.
    let vertices = HashMap::from([(&start_vertex, &start_point), (&end_vertex, &end_point)]);
    let points = HashMap::from([(&start_point, pt_a), (&end_point, pt_b)]);
    let pos_circle = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("valid circle"),
    ));
    let (geom_pos, start_aligned_pos) = super::project_edge(
        &edge,
        &vertices,
        &points,
        &HashMap::from([(&curve_id, &pos_circle)]),
        frame,
        None,
        &mut cadmpeg_parasolid::xt::emitted::lane_refusal::LaneRefusals::new(),
    )
    .expect("positive arc projects");
    let crate::design_read::sketches::SketchGeometryDefinition::Arc {
        start_angle,
        end_angle,
        ..
    } = geom_pos.definition()
    else {
        panic!("expected arc");
    };
    assert!(start_aligned_pos);
    assert!(end_angle.get() > start_angle.get());
    assert!((start_angle.get() - a).abs() < EPS_ANGLE);
    assert!(
        ((end_angle.get() - start_angle.get()) - (std::f64::consts::TAU - 5.0)).abs() < EPS_ANGLE
    );

    // Case 2: -z carrier axis from -2.5 to +2.5 turns CW, so CCW runs from +2.5 to -2.5 with start_aligned = false.
    let points_neg = HashMap::from([(&start_point, pt_b), (&end_point, pt_a)]);
    let neg_circle = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("valid circle"),
    ));
    let (geom_neg, start_aligned_neg) = super::project_edge(
        &edge,
        &vertices,
        &points_neg,
        &HashMap::from([(&curve_id, &neg_circle)]),
        frame,
        None,
        &mut cadmpeg_parasolid::xt::emitted::lane_refusal::LaneRefusals::new(),
    )
    .expect("negative arc projects");
    let crate::design_read::sketches::SketchGeometryDefinition::Arc {
        start_angle,
        end_angle,
        ..
    } = geom_neg.definition()
    else {
        panic!("expected arc");
    };
    assert!(!start_aligned_neg);
    assert!(end_angle.get() > start_angle.get());
    assert!((start_angle.get() - a).abs() < EPS_ANGLE);
    assert!(
        ((end_angle.get() - start_angle.get()) - (std::f64::consts::TAU - 5.0)).abs() < EPS_ANGLE
    );
}
