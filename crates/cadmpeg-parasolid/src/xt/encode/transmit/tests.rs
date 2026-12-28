// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the neutral-binary transmit writer.

use super::write_transmit_stream;
use crate::records::{PrimaryRead, PrimaryRecords};
use crate::test_support::derived::{derived_model, linear_sweep};
use crate::test_support::mesh::profile;
use offset_fixture::offset;

#[test]
fn a_weighted_pole_beyond_the_real_range_is_refused() {
    let poles = [1.0e300, 0.0, 0.0].map(|coordinate| {
        crate::xt::encode::length::weighted_metres(coordinate, 1.0e20, profile().length_scale)
    });
    let mut out = super::Sink {
        bytes: Vec::new(),
        declared: None,
    };
    assert!(matches!(
        super::write_real_array(&mut out, 2, &poles),
        Err(cadmpeg_core::CodecError::NotImplemented(_))
    ));
    assert!(out.is_empty());
}

fn cube_stream() -> Vec<u8> {
    let ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let profile = profile();
    write_transmit_stream(&ir, &profile).expect("the cube states a transmit stream")
}

fn coloured_cube_stream() -> Vec<u8> {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    ir.geometry.faces[0].color = cadmpeg_ir::topology::Color::new(0.25, 0.5, 0.75, 1.0);
    let profile = profile();
    write_transmit_stream(&ir, &profile).expect("the cube states a transmit stream")
}

#[test]
fn a_coloured_cube_writes_its_attribute_family() {
    use crate::xt::attribute::{attribute_facts_with_primary, AttributeFieldValue};

    let stream = coloured_cube_stream();
    let records = framed(&stream);
    assert_eq!(records.stop_offset(), None);
    let facts =
        attribute_facts_with_primary(&stream, Some(&records)).expect("attribute facts decode");
    assert!(facts.unresolved.is_empty(), "{:?}", facts.unresolved);
    assert!(
        facts.instances.iter().any(|instance| {
            instance.fields.iter().any(|field| {
                matches!(field, AttributeFieldValue::Real(values) if values.as_slice() == [0.25, 0.5, 0.75])
            })
        }),
        "expected colour [0.25, 0.5, 0.75] in {:?}",
        facts.instances
    );
}

pub(super) fn pcurve_model() -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry};
    use cadmpeg_ir::scalar::DirectedParameterRange;
    use cadmpeg_ir::topology::PcurveUse;
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let mut ends = crate::test_support::pcurve::first_coedge_ends(&ir).expect("the coedge ends");
    if ir.geometry.coedges[0].sense == cadmpeg_ir::topology::Sense::Reversed {
        ends.reverse();
    }
    let [start, end] = ends;
    let pcurve_id =
        cadmpeg_ir::ids::PcurveId::mint("test:model:pcurve#line").expect("identity grammar");
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(
                start,
                cadmpeg_ir::math::Point2::new(end.u - start.u, end.v - start.v),
            )
            .expect("line pcurve"),
        ),
        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
    });
    ir.geometry.coedges[0].pcurves.push(PcurveUse {
        parameter_range: Some(
            DirectedParameterRange::new([0.0, 1.0]).expect("ordered parameter range"),
        ),
        ..PcurveUse::new(pcurve_id)
    });
    ir
}

fn pcurve_stream() -> Vec<u8> {
    let ir = pcurve_model();
    let profile = profile();
    write_transmit_stream(&ir, &profile).expect("the pcurve states a transmit stream")
}

fn carrier_model() -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::analytic::{
        CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, SphereSurface, TorusSurface,
    };
    use cadmpeg_ir::geometry::nurbs::{
        NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis,
    };
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let mut next_id = 0u32;
    let mut add_surface = |ir: &mut cadmpeg_ir::document::CadIr,
                           geometry: SolvedSurfaceGeometry| {
        let id = cadmpeg_ir::ids::SurfaceId::mint(format!("test:model:surf#carrier{next_id}"))
            .expect("identity grammar");
        next_id += 1;
        ir.geometry
            .surfaces
            .push(Surface::new(id, SurfaceGeometry::Solved(geometry)));
    };
    let origin = Point3::new(0.0, 0.0, 0.0);
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    add_surface(
        &mut ir,
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(origin, axis, reference, 2.0).expect("cylinder"),
        ),
    );
    add_surface(
        &mut ir,
        SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(origin, axis, reference, 3.0, 1.0, 0.5).expect("cone"),
        ),
    );
    add_surface(
        &mut ir,
        SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(origin, axis, reference, 4.0).expect("sphere"),
        ),
    );
    add_surface(
        &mut ir,
        SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(origin, axis, reference, 5.0, 1.0).expect("torus"),
        ),
    );
    let rows = (0..4)
        .map(|u| {
            let angle = std::f64::consts::FRAC_PI_2 * f64::from(u);
            (0..3)
                .map(|v| Point3::new(angle.cos(), angle.sin(), f64::from(v)))
                .collect()
        })
        .collect();
    let nurbs_surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(2, vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0], true),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 3.0], true),
        NurbsPoleGrid::Polynomial { rows },
        false,
    )
    .expect("periodic surface");
    let surface_id =
        cadmpeg_ir::ids::SurfaceId::mint("test:model:surf#periodic").expect("identity grammar");
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs_surface)),
    ));
    ir.geometry.faces[0].surface = surface_id;
    let mut add_curve = |ir: &mut cadmpeg_ir::document::CadIr, geometry: SolvedCurveGeometry| {
        let id = cadmpeg_ir::ids::CurveId::mint(format!("test:model:curve#carrier{next_id}"))
            .expect("identity grammar");
        next_id += 1;
        ir.geometry
            .curves
            .push(Curve::new(id, CurveGeometry::Solved(geometry)));
    };
    add_curve(
        &mut ir,
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(origin, axis, reference, 6.0).expect("circle"),
        ),
    );
    add_curve(
        &mut ir,
        SolvedCurveGeometry::Ellipse(
            EllipseCurve::try_new(origin, axis, reference, 7.0, 2.0).expect("ellipse"),
        ),
    );
    let poles = vec![
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("finite pole"),
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0)).expect("finite pole"),
    ];
    let nurbs_curve = NurbsCurve::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        NurbsPoles3::Polynomial { points: poles },
        false,
    )
    .expect("line-like NURBS curve");
    let curve_id =
        cadmpeg_ir::ids::CurveId::mint("test:model:curve#nurbs").expect("identity grammar");
    ir.geometry.curves.push(Curve::new(
        curve_id,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs_curve)),
    ));
    ir
}

fn carrier_stream() -> Vec<u8> {
    let ir = carrier_model();
    let profile = profile();
    write_transmit_stream(&ir, &profile).expect("the carriers state a transmit stream")
}

pub(super) fn extended_model() -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, PointId, ShellId, VertexId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::scalar::ParameterInterval;
    use cadmpeg_ir::topology::{CoedgeUseCurve, Point, Shell, Vertex};
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let curve_id = CurveId::mint("test:model:curve#local").expect("identity grammar");
    ir.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                .expect("line carrier"),
        )),
    ));
    ir.geometry.coedges[1].use_curve = Some(CoedgeUseCurve {
        curve: curve_id,
        parameter_range: ParameterInterval::new([0.0, 1.0]).expect("ordered interval"),
    });
    let region = ir.geometry.regions[0].id.clone();
    let mut free = Vec::new();
    for (ordinal, position) in [[0.0, 0.0, 12.0], [5.0, 0.0, 12.0]].into_iter().enumerate() {
        let point_id =
            PointId::mint(format!("test:model:point#free{ordinal}")).expect("identity grammar");
        ir.geometry.points.push(Point::new(
            point_id.clone(),
            FinitePoint3::new(Point3::new(position[0], position[1], position[2]))
                .expect("finite point"),
            None,
        ));
        let vertex_id =
            VertexId::mint(format!("test:model:vertex#free{ordinal}")).expect("identity grammar");
        ir.geometry
            .vertices
            .push(Vertex::new(vertex_id.clone(), point_id));
        free.push(vertex_id);
    }
    let shell = Shell::with_members(
        ShellId::mint("test:model:shell#free").expect("identity grammar"),
        region,
        Vec::new(),
        free,
    );
    ir.geometry.regions[0].push_shell(shell.id.clone());
    ir.geometry.shells.push(shell);
    ir
}

#[test]
fn a_free_vertex_shell_and_local_curve_state_their_records() {
    let ir = extended_model();
    let profile = profile();
    let stream = write_transmit_stream(&ir, &profile).expect("the extended model writes");
    let records = framed(&stream);
    assert_eq!(records.stop_offset(), None, "every extended record frames");
    let kinds: Vec<u16> = records.nodes().map(|node| node.kind()).collect();
    assert!(
        kinds.contains(&133),
        "the local curve trim exists: {kinds:?}"
    );
    let shell_vertex = records
        .nodes()
        .filter(|node| node.kind() == 13)
        .any(|node| node.pointer("vertex").is_some());
    assert!(shell_vertex, "a SHELL states a free-vertex chain");
    let fin_curve = records
        .nodes()
        .filter(|node| node.kind() == 17)
        .any(|node| node.pointer("curve").is_some());
    assert!(fin_curve, "a FIN states a local curve reference");
    let vertex_chain = records
        .nodes()
        .filter(|node| node.kind() == 18)
        .any(|node| node.pointer("next").is_some());
    assert!(vertex_chain, "the free-vertex chain links its vertices");
}

#[test]
fn a_parameter_space_curve_states_its_record_family() {
    use crate::records::node_type as kind;

    let stream = pcurve_stream();
    let records = framed(&stream);
    assert_eq!(records.stop_offset(), None, "the pcurve records frame");
    let count = |tag: u16| records.nodes().filter(|node| node.kind() == tag).count();
    assert_eq!(
        (
            count(kind::B_CURVE),
            count(kind::CURVE_DATA),
            count(kind::NURBS_CURVE),
            count(kind::SP_CURVE),
        ),
        (1, 1, 1, 1)
    );
    let trimmed = read_back(&stream).trimmed_curves();
    assert!(
        trimmed
            .iter()
            .any(|curve| curve.state.parameters() == [0.0, 1.0]),
        "expected trimmed curve over [0.0, 1.0], got {trimmed:?}"
    );
}

#[test]
fn a_pcurve_range_trims_a_use_that_states_no_range() {
    let trimmed_count = |range: Option<[f64; 2]>| {
        let mut ir = pcurve_model();
        ir.geometry.coedges[0].pcurves[0].parameter_range = None;
        ir.geometry.pcurves.last_mut().expect("the pcurve").metadata =
            cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                None,
                range.map(|range| {
                    cadmpeg_ir::scalar::FiniteVector::new(range).expect("finite range")
                }),
                None,
            );
        let stream =
            write_transmit_stream(&ir, &profile()).expect("the pcurve states a transmit stream");
        let records = framed(&stream);
        records
            .nodes()
            .filter(|node| node.kind() == crate::records::node_type::TRIMMED_CURVE)
            .count()
    };
    assert_eq!(trimmed_count(Some([0.25, 0.75])), trimmed_count(None) + 1);
}

#[test]
fn a_nurbs_and_analytic_carrier_family_states_its_records() {
    use crate::records::node_type as kind;
    use crate::xt::node_kind::NodeKind;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let stream = carrier_stream();
    let records = framed(&stream);
    assert_eq!(records.stop_offset(), None, "every carrier record frames");
    let count = |tag: u16| records.nodes().filter(|node| node.kind() == tag).count();
    for tag in [
        kind::CIRCLE,
        kind::ELLIPSE,
        kind::CYLINDER,
        kind::CONE,
        kind::SPHERE,
        kind::TORUS,
        kind::B_SURFACE,
        kind::SURFACE_DATA,
        kind::NURBS_SURF,
        kind::B_CURVE,
        kind::CURVE_DATA,
        kind::NURBS_CURVE,
    ] {
        assert_eq!(count(tag), 1, "expected 1 node of type {tag}");
    }
    assert!(count(kind::KNOT_MULT) >= 2 && count(kind::KNOT_SET) >= 2);
    let graph = read_back(&stream);
    let [cyl] = graph
        .of_kind(NodeKind::Cylinder)
        .filter_map(crate::xt::topology::Node::surface_geometry)
        .collect::<Vec<_>>()
        .try_into()
        .expect("one decoded cylinder");
    assert!(
        matches!(cyl, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(c))
            if (c.radius().get() - 2.0).abs() <= METRE_ROUND_TRIP_TOLERANCE)
    );
    let [cone] = graph
        .of_kind(NodeKind::Cone)
        .filter_map(crate::xt::topology::Node::surface_geometry)
        .collect::<Vec<_>>()
        .try_into()
        .expect("one decoded cone");
    assert!(matches!(
        cone,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_))
    ));
    let [sphere] = graph
        .of_kind(NodeKind::Sphere)
        .filter_map(crate::xt::topology::Node::surface_geometry)
        .collect::<Vec<_>>()
        .try_into()
        .expect("one decoded sphere");
    assert!(
        matches!(sphere, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(s))
            if (s.radius().get() - 4.0).abs() <= METRE_ROUND_TRIP_TOLERANCE)
    );
    let [torus] = graph
        .of_kind(NodeKind::Torus)
        .filter_map(crate::xt::topology::Node::surface_geometry)
        .collect::<Vec<_>>()
        .try_into()
        .expect("one decoded torus");
    assert!(
        matches!(torus, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(t))
            if (t.major_radius().get() - 5.0).abs() <= METRE_ROUND_TRIP_TOLERANCE
                && (t.minor_radius().get() - 1.0).abs() <= METRE_ROUND_TRIP_TOLERANCE)
    );
}

#[test]
fn a_bounded_nurbs_edge_states_its_interval_as_a_trimmed_curve() {
    use crate::xt::node_kind::NodeKind;
    let ir = carrier_model();
    let curve = ir
        .geometry
        .curves
        .last()
        .expect("the NURBS curve")
        .id
        .clone();
    let points = curve_points(&ir, &curve, [0.25, 0.75]);
    let (graph, trimmed) = bounded_edge_trim(ir, curve, [0.25, 0.75]);
    assert_eq!(trimmed.state.parameters(), [0.25, 0.75]);
    assert_trim_points(&points, &trimmed);
    assert!(graph.get(NodeKind::BCurve, trimmed.state.basis()).is_some());
}

fn curve_points(
    ir: &cadmpeg_ir::document::CadIr,
    id: &cadmpeg_ir::ids::CurveId,
    parameters: [f64; 2],
) -> [cadmpeg_ir::math::Point3; 2] {
    let curve = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *id)
        .expect("the curve");
    parameters.map(|parameter| {
        cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &curve.geometry,
            parameter,
        )
        .expect("a curve point")
        .get()
    })
}

fn assert_trim_points(
    points: &[cadmpeg_ir::math::Point3; 2],
    trimmed: &crate::xt::topology::TrimmedCurve,
) {
    for (point, stated) in points.iter().zip(trimmed.state.points()) {
        let stated = cadmpeg_ir::math::Point3::from(stated);
        assert!(
            cadmpeg_ir::math::Point3::distance(*point, stated) <= super::LINEAR_RESOLUTION_MM,
            "{point:?} is written as {stated:?}"
        );
    }
}

fn bounded_edge_trim(
    mut ir: cadmpeg_ir::document::CadIr,
    curve: cadmpeg_ir::ids::CurveId,
    interval: [f64; 2],
) -> (
    crate::xt::topology::Graph,
    crate::xt::topology::TrimmedCurve,
) {
    for edge in &mut ir.geometry.edges {
        edge.set_param_range(None);
    }
    ir.geometry.edges[0].carrier = cadmpeg_ir::topology::EdgeCarrier::Bounded(
        curve,
        cadmpeg_ir::scalar::ParameterInterval::new(interval).expect("an interval"),
    );
    let stream = write_transmit_stream(&ir, &profile()).expect("the edge states a stream");
    let graph = read_back(&stream);
    let [trimmed] = graph.trimmed_curves()[..] else {
        panic!("one trimmed curve")
    };
    assert!(graph
        .of_kind(crate::xt::node_kind::NodeKind::Edge)
        .filter_map(crate::xt::topology::Node::edge_fields)
        .any(|edge| edge.curve.map(u32::from) == Some(trimmed.xmt)));
    (graph, trimmed)
}

#[test]
fn a_bounded_line_edge_states_its_interval_in_metres() {
    let ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let curve = ir.geometry.edges[0]
        .carrier
        .curve()
        .expect("a line")
        .clone();
    let points = curve_points(&ir, &curve, [2.0, 10.0]);
    let (graph, trimmed) = bounded_edge_trim(ir, curve, [2.0, 10.0]);
    assert_trim_points(&points, &trimmed);
    let parameters = trimmed.state.parameters();
    assert!((parameters[0] - 0.002).abs() <= 1.0e-15);
    assert!((parameters[1] - 0.010).abs() <= 1.0e-15);
    assert!(graph
        .get(crate::xt::node_kind::NodeKind::Line, trimmed.state.basis())
        .is_some());
}

#[test]
fn bounded_circle_and_ellipse_edges_state_their_intervals_in_radians() {
    use crate::xt::node_kind::NodeKind;
    let ir = carrier_model();
    let count = ir.geometry.curves.len();
    for (index, node_kind) in [
        (count - 3, NodeKind::Circle),
        (count - 2, NodeKind::Ellipse),
    ] {
        let curve = ir.geometry.curves[index].id.clone();
        let points = curve_points(&ir, &curve, [-0.5, 2.0]);
        let (graph, trimmed) = bounded_edge_trim(ir.clone(), curve, [-0.5, 2.0]);
        assert_trim_points(&points, &trimmed);
        assert_eq!(trimmed.state.parameters(), [-0.5, 2.0]);
        assert!(graph.get(node_kind, trimmed.state.basis()).is_some());
    }
}

#[test]
fn an_unbounded_edge_states_no_trimmed_curve() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    for edge in &mut ir.geometry.edges {
        edge.set_param_range(None);
    }
    let stream = write_transmit_stream(&ir, &profile()).expect("the cube states a stream");
    assert!(read_back(&stream).trimmed_curves().is_empty());
}

#[test]
fn a_face_tolerance_states_its_metre_value() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    ir.geometry.faces[0].tolerance = cadmpeg_ir::scalar::PositiveLength::new(0.025);
    let stream = write_transmit_stream(&ir, &profile()).expect("the cube states a stream");
    let tolerances: Vec<f64> = read_back(&stream)
        .of_kind(crate::xt::node_kind::NodeKind::Face)
        .filter_map(crate::xt::topology::Node::face_fields)
        .map(crate::xt::topology::FaceFields::tolerance)
        .collect();
    assert_eq!(tolerances.len(), 6);
    assert_eq!(
        tolerances
            .iter()
            .filter(|value| **value == crate::xt::driver::MISSING_TOLERANCE)
            .count(),
        5
    );
    assert!(tolerances
        .iter()
        .any(|value| (value - 0.000_025).abs() <= 1.0e-18));
}

#[test]
fn every_written_node_frames_under_the_base_schema() {
    use crate::records::node_type as kind;

    let stream = cube_stream();
    let records = framed(&stream);
    assert_eq!(records.stop_offset(), None);
    let count = |tag: u16| records.nodes().filter(|node| node.kind() == tag).count();
    assert_eq!(
        [
            count(kind::BODY),
            count(kind::REGION),
            count(kind::SHELL),
            count(kind::FACE),
            count(kind::LOOP),
            count(kind::EDGE),
            count(kind::FIN),
            count(kind::VERTEX),
            count(kind::POINT),
            count(kind::LINE),
            count(kind::PLANE),
        ],
        [1, 2, 2, 6, 6, 12, 24, 8, 8, 12, 6]
    );
    assert_eq!(
        records.nodes().last().map(|node| node.range().end),
        Some(stream.len() - 4)
    );
}

const CIRCLE_UV_TOLERANCE: f64 = 1.0e-12;

fn assert_written_turn(
    geometry: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
    center: [f64; 2],
    axes: [[f64; 2]; 2],
    start: f64,
) {
    let turn = std::f64::consts::TAU;
    let (nurbs, parameters) =
        super::reference_spline(geometry, &"turn", [start, start + turn], &profile())
            .expect("a written turn");
    let quarter = std::f64::consts::FRAC_PI_2;
    let expected: Vec<f64> = [0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0]
        .into_iter()
        .map(|index| start + index * quarter)
        .collect();
    let knots = nurbs.knots().as_slice();
    assert_eq!(knots.len(), expected.len());
    assert!(knots
        .iter()
        .zip(&expected)
        .all(|(knot, expected)| (knot - expected).abs() <= CIRCLE_UV_TOLERANCE));
    let written = cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
        nurbs: nurbs.into_owned(),
    };
    for step in 0..=16_u8 {
        let angle = start + turn * f64::from(step) / 16.0;
        let expected = [0, 1]
            .map(|lane| center[lane] + angle.cos() * axes[0][lane] + angle.sin() * axes[1][lane]);
        let point = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &written,
            parameters.written(angle),
        )
        .expect("a pcurve point");
        assert!(
            (point.u - expected[0]).abs() <= CIRCLE_UV_TOLERANCE
                && (point.v - expected[1]).abs() <= CIRCLE_UV_TOLERANCE,
            "start {start}, angle {angle}: {point:?} != {expected:?}"
        );
    }
}

#[test]
fn quarter_arcs_evaluate_the_circle_at_the_mapped_angle() {
    use cadmpeg_ir::geometry::pcurve::{CirclePcurve, PcurveGeometry};
    use cadmpeg_ir::math::Point2;

    let center = [0.5, -2.0];
    let axes = [[0.6, 0.8], [-0.8, 0.6]];
    let radius = 3.0;
    let quarter = std::f64::consts::FRAC_PI_2;
    let [x_axis, y_axis] = axes.map(|[u, v]| Point2::new(u, v));
    let circle = PcurveGeometry::Circle(
        CirclePcurve::try_new(Point2::new(center[0], center[1]), x_axis, y_axis, radius)
            .expect("a circle"),
    );
    for start in [0.0, -quarter, 3.0 * quarter] {
        let scaled = axes.map(|axis| axis.map(|value| radius * value));
        assert_written_turn(&circle, center, scaled, start);
    }
}

#[test]
fn quarter_arcs_evaluate_a_skew_harmonic_curve_at_the_mapped_angle() {
    use cadmpeg_ir::geometry::pcurve::{HarmonicPcurve, PcurveGeometry};
    use cadmpeg_ir::math::Point2;

    let center = [1.5, 0.25];
    let axes = [[2.0, 0.5], [-0.3, 0.7]];
    let quarter = std::f64::consts::FRAC_PI_2;
    let [cosine, sine] = axes.map(|[u, v]| Point2::new(u, v));
    let harmonic = PcurveGeometry::Harmonic(
        HarmonicPcurve::try_new(Point2::new(center[0], center[1]), cosine, sine)
            .expect("a harmonic curve"),
    );
    for start in [0.0, -quarter, 2.0 * quarter] {
        assert_written_turn(&harmonic, center, axes, start);
    }
}

#[test]
fn a_harmonic_curve_is_written_from_the_quarter_angle_below_its_use() {
    let quarter = std::f64::consts::FRAC_PI_2;
    for (extent, first, arcs) in [
        ([0.1, 0.2], 0.0, 4.0),
        ([-0.1, 0.2], -1.0, 4.0),
        ([0.1, 0.1 + std::f64::consts::TAU], 0.0, 5.0),
        ([2.0 * quarter, 10.0 * quarter], 2.0, 8.0),
    ] {
        assert_eq!(
            super::quarter_range(extent),
            Some([first * quarter, first * quarter + arcs * quarter])
        );
    }
    assert_eq!(super::quarter_range([0.1, 8.0 * quarter + 0.1]), None);
}

#[test]
fn a_placed_pcurve_is_written_through_its_placement() {
    use cadmpeg_ir::geometry::pcurve::{CirclePcurve, LinePcurve, PcurveGeometry, PlacedPcurve};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::transform::Transform2;

    let line = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(1.0, 2.0), Point2::new(0.5, -1.0)).expect("a line"),
    );
    let circle = PcurveGeometry::Circle(
        CirclePcurve::try_new(
            Point2::new(1.0, 2.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            2.0,
        )
        .expect("a circle"),
    );
    for basis in [line, circle] {
        let placed = PcurveGeometry::Transformed(
            PlacedPcurve::try_new(
                Box::new(basis),
                Transform2::affine([[0.0, -2.0, 3.0], [1.0, 0.0, 4.0]]).expect("a finite map"),
            )
            .expect("a placed pcurve"),
        );
        let (nurbs, parameters) =
            super::reference_spline(&placed, &"placed", [0.25, 1.25], &profile())
                .expect("a written placed pcurve");
        let written = PcurveGeometry::Nurbs {
            nurbs: nurbs.into_owned(),
        };
        for parameter in [0.25, 0.5, 1.25] {
            let [expected, actual] = [
                (&placed, parameter),
                (&written, parameters.written(parameter)),
            ]
            .map(|(geometry, parameter)| {
                cadmpeg_ir::eval::decode::pcurve_uv(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    geometry,
                    parameter,
                )
                .expect("a pcurve point")
            });
            assert!(
                (expected.u - actual.u).abs() <= CIRCLE_UV_TOLERANCE
                    && (expected.v - actual.v).abs() <= CIRCLE_UV_TOLERANCE
            );
        }
    }
}

fn blend_model(
    radius: f64,
    supports: Option<[Option<cadmpeg_ir::geometry::blends::BlendSupport>; 2]>,
) -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload;
    use cadmpeg_ir::geometry::{
        blends::BlendCrossSection, blends::BlendRadiusLaw, blends::BlendSupport,
        legacy_cache::CacheContract, procedural_surfaces::ProceduralSurfaceDefinition,
        ProceduralSurface, Surface, SurfaceGeometry,
    };
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let supports = supports.unwrap_or_else(|| {
        [
            Some(BlendSupport {
                surface: ir.geometry.surfaces[0].id.clone(),
                reversed: radius.is_sign_negative(),
            }),
            Some(BlendSupport {
                surface: ir.geometry.surfaces[1].id.clone(),
                reversed: !radius.is_sign_negative(),
            }),
        ]
    });
    let construction =
        cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:model:blend#0").expect("identity grammar");
    let surface =
        cadmpeg_ir::ids::SurfaceId::mint("test:model:blend-surf#0").expect("identity grammar");
    let blend = BlendSurfacePayload::try_new(
        supports,
        Some(ir.geometry.curves[0].id.clone()),
        BlendRadiusLaw::Constant {
            signed_radius: cadmpeg_ir::scalar::Length::new(radius).expect("a finite radius"),
        },
        BlendCrossSection::Circular,
        CacheContract::from_form(None),
    )
    .expect("a constant-radius blend");
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Blend(blend),
        None,
    ));
    ir.geometry.surfaces.push(Surface::new(
        surface,
        SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
    ));
    ir
}

#[test]
fn a_rolling_ball_blend_states_its_blend_surf_fields() {
    let ir = blend_model(2.0, None);
    let stream = write_transmit_stream(&ir, &profile()).expect("the blend states a stream");
    let records = framed(&stream);
    assert_eq!(records.stop_offset(), None, "every node frames");
    let blend = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::BLEND_SURF)
        .expect("a BLEND_SURF node");
    assert_eq!(blend.char("blend_type"), Some(b'R'));
    assert_eq!(blend.char("sense"), Some(b'+'));
    let supports = blend.pointer_array::<2>("surface").expect("two supports");
    let planes: Vec<u32> = records
        .nodes()
        .filter(|node| node.kind() == crate::records::node_type::PLANE)
        .map(|node| node.index())
        .collect();
    assert_eq!(
        &planes[..2],
        &supports,
        "the supports name the first two planes"
    );
    let lines: Vec<u32> = records
        .nodes()
        .filter(|node| node.kind() == crate::records::node_type::LINE)
        .map(|node| node.index())
        .collect();
    assert_eq!(
        blend.pointer("spine"),
        Some(lines[0]),
        "the spine names the first line"
    );
    assert_eq!(
        blend.real_array::<2>("range"),
        Some([2.0e-3, -2.0e-3]),
        "signed metre offsets of the forward and reversed supports"
    );
    assert_eq!(blend.real_array::<2>("thumb_weight"), Some([1.0, 1.0]));
    assert_eq!(blend.pointer_array::<2>("boundary"), Some([1, 1]));
    assert_eq!(blend.pointer("start"), Some(1));
    assert_eq!(blend.pointer("end"), Some(1));
}

#[test]
fn negative_and_zero_blend_radii_state_signed_ranges() {
    for (radius, expected) in [(-2.0, [-2.0e-3_f64, 2.0e-3]), (0.0, [0.0, -0.0])] {
        let ir = blend_model(radius, None);
        let stream = write_transmit_stream(&ir, &profile()).expect("the blend states a stream");
        let records = framed(&stream);
        let blend = records
            .nodes()
            .find(|node| node.kind() == crate::records::node_type::BLEND_SURF)
            .expect("a BLEND_SURF node");
        let range = blend.real_array::<2>("range").expect("two ranges");
        assert_eq!(
            range.map(f64::to_bits),
            expected.map(f64::to_bits),
            "radius {radius}"
        );
    }
}

#[test]
fn a_blend_without_a_support_surface_is_refused() {
    let ir = blend_model(2.0, Some([None, None]));
    let error = write_transmit_stream(&ir, &profile()).expect_err("no support surface");
    assert!(
        matches!(error, cadmpeg_core::CodecError::NotImplemented(ref reason) if reason.contains("support")),
        "the refusal is not a missing-support writer refusal: {error:?}"
    );
}

#[test]
fn a_blend_whose_radius_sign_disagrees_with_its_first_support_states_the_side_signs() {
    let base = blend_model(2.0, None);
    let supports = [0, 1].map(|index| {
        Some(cadmpeg_ir::geometry::blends::BlendSupport {
            surface: base.geometry.surfaces[index].id.clone(),
            reversed: true,
        })
    });
    let ir = blend_model(2.0, Some(supports));
    assert_eq!(
        crate::xt::encode::writable_model(&ir)
            .expect("the model is writable")
            .restated_blend_radii
            .len(),
        1
    );
    let stream = write_transmit_stream(&ir, &profile()).expect("the blend states its sides");
    let records = framed(&stream);
    let blend = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::BLEND_SURF)
        .expect("a BLEND_SURF node");
    let range = blend.real_array::<2>("range").expect("two ranges");
    assert!(
        range.iter().all(|value| value.is_sign_negative()),
        "{range:?}"
    );
}

pub(super) fn surface_curve_model(range: [f64; 2]) -> cadmpeg_ir::document::CadIr {
    surface_curve_model_with(range, false, 1)
}

fn surface_curve_model_with(
    range: [f64; 2],
    periodic: bool,
    degree: u32,
) -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::geometry::{
        intersection_curves::IntcurveSupportContext, intersection_curves::IntcurveSupportSide,
        procedural_curves::ProceduralCurveDefinition, surface_curves::SurfaceCurveFamily, Curve,
        CurveGeometry, ProceduralCurve,
    };
    use cadmpeg_ir::math::Point2;
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let edge = ir.geometry.edges[0].id.clone();
    let owner_loop = ir
        .geometry
        .coedges
        .iter()
        .find(|coedge| coedge.edge == edge)
        .expect("a coedge of the edge")
        .owner_loop
        .clone();
    let surface = ir
        .geometry
        .faces
        .iter()
        .find(|face| face.loops.stated().any(|loop_id| *loop_id == owner_loop))
        .expect("the face of the coedge")
        .surface
        .clone();
    let (knots, poles) = if degree == 1 {
        (
            vec![0.0, 0.0, 2.0, 2.0],
            vec![Point2::new(0.0, 0.0), Point2::new(2.0, 0.0)],
        )
    } else {
        (
            vec![0.0, 0.0, 0.0, 2.0, 2.0, 2.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 1.0),
                Point2::new(2.0, 0.0),
            ],
        )
    };
    let pcurve =
        PcurveNurbs::from_lanes(degree, knots, poles, None, periodic).expect("NURBS pcurve");
    let curve =
        cadmpeg_ir::ids::CurveId::mint("test:model:crv#surface-curve").expect("identity grammar");
    let construction =
        cadmpeg_ir::ids::ProceduralCurveId::mint("test:model:construction#surface-curve")
            .expect("identity grammar");
    ir.geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
    ));
    ir.geometry
        .add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                construction,
                ProceduralCurveDefinition::SurfaceCurve {
                    family: SurfaceCurveFamily::Parametric {
                        context: IntcurveSupportContext::try_new(
                            [
                                IntcurveSupportSide {
                                    surface: Some(surface),
                                    pcurve: Some(PcurveGeometry::Nurbs { nurbs: pcurve }.into()),
                                    ..IntcurveSupportSide::new()
                                },
                                IntcurveSupportSide::new(),
                            ],
                            range,
                            [Vec::new(), Vec::new(), Vec::new()],
                        )
                        .expect("support context"),
                        tail: None,
                    },
                    fit_tolerance: None,
                },
            ),
        )
        .expect("the construction attaches");
    ir.geometry.edges[0].carrier = cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(curve));
    ir
}

/// The periodic and the closed mark of each B-curve and of each direction of
/// each B-surface.
fn periodic_and_closed(stream: &[u8]) -> Vec<(u16, Option<bool>, Option<bool>)> {
    use crate::records::node_type as kind;
    framed(stream)
        .nodes()
        .flat_map(|node| {
            let names: &[[&str; 2]] = match node.kind() {
                kind::NURBS_CURVE => &[["periodic", "closed"]],
                kind::NURBS_SURF => &[["u_periodic", "u_closed"], ["v_periodic", "v_closed"]],
                _ => &[],
            };
            names
                .iter()
                .map(|[periodic, closed]| {
                    (node.kind(), node.logical(periodic), node.logical(closed))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn a_periodic_spline_states_that_it_is_closed() {
    use crate::records::node_type as kind;
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::Point3;

    let mut in_space = carrier_model();
    let points = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]
        .map(|[x, y]| {
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(x, y, 0.0)).expect("finite pole")
        })
        .to_vec();
    let curve = NurbsCurve::new(
        2,
        vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
        NurbsPoles3::Polynomial { points },
        true,
    )
    .expect("periodic curve");
    in_space.geometry.curves.push(Curve::new(
        cadmpeg_ir::ids::CurveId::mint("test:model:curve#periodic").expect("identity grammar"),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
    ));
    let on_surface = surface_curve_model_with([0.0, 2.0], true, 1);
    for (ir, kinds) in [
        (in_space, &[kind::NURBS_CURVE, kind::NURBS_SURF][..]),
        (on_surface, &[kind::NURBS_CURVE][..]),
    ] {
        let stream = write_transmit_stream(&ir, &profile()).expect("the model states a stream");
        let marks = periodic_and_closed(&stream);
        for expected in kinds {
            assert!(marks.contains(&(*expected, Some(true), Some(true))));
        }
        assert!(marks.iter().all(|(_, periodic, closed)| periodic == closed));
    }
}

#[test]
fn a_surface_curve_on_part_of_its_pcurve_states_a_trimmed_curve() {
    let kinds = |range: [f64; 2]| {
        let stream = write_transmit_stream(&surface_curve_model(range), &profile())
            .expect("the surface curve states a stream");
        let PrimaryRead::Framed(records) = PrimaryRecords::read_source(&stream).expect("frames")
        else {
            panic!("the transmit header is not primary");
        };
        let count = |kind: u16| records.nodes().filter(|node| node.kind() == kind).count();
        (
            count(crate::records::node_type::TRIMMED_CURVE),
            count(crate::records::node_type::SP_CURVE),
        )
    };
    let (full_trimmed, full_surface) = kinds([0.0, 2.0]);
    assert_eq!(kinds([0.5, 1.5]), (full_trimmed + 1, full_surface));
}

#[test]
fn a_trimmed_surface_curve_states_its_end_points_on_the_support() {
    let ir = surface_curve_model([0.5, 1.5]);
    let id = ir
        .geometry
        .curves
        .last()
        .expect("the surface curve")
        .id
        .clone();
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let points = [0.5, 1.5].map(|parameter| {
        cadmpeg_ir::eval::model_curve_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &index,
            &id,
            parameter,
        )
        .expect("a surface-curve point")
        .get()
    });
    let stream = write_transmit_stream(&ir, &profile()).expect("a stream");
    let graph = read_back(&stream);
    let trimmed = graph
        .trimmed_curves()
        .into_iter()
        .find(|trimmed| trimmed.state.parameters() == [0.5, 1.5])
        .expect("the trim of the surface curve");
    assert_trim_points(&points, &trimmed);
}

const DERIVED_UNIT_LENGTH_TOLERANCE: f64 = 1.0e-12;

const METRE_ROUND_TRIP_TOLERANCE: f64 = 1.0e-12;

fn example_cube() -> cadmpeg_ir::document::CadIr {
    cadmpeg_ir::examples::unit_cube().expect("the example cube")
}

fn framed(stream: &[u8]) -> PrimaryRecords<'_> {
    match PrimaryRecords::read_source(stream).expect("the stream frames") {
        PrimaryRead::Framed(records) => records,
        PrimaryRead::UnestablishedBase { base, .. } => panic!("base {base} is unestablished"),
        PrimaryRead::NotPrimary => panic!("the transmit header is not primary"),
    }
}

fn read_back(stream: &[u8]) -> crate::xt::topology::Graph {
    crate::xt::topology::Graph::parse_source(
        stream,
        &crate::xt::layout_profile::ParasolidFixedLayout,
    )
    .expect("the written stream parses")
}

fn indices_of(records: &PrimaryRecords<'_>, kind: u16) -> Vec<u32> {
    records
        .nodes()
        .filter(|node| node.kind() == kind)
        .map(|node| node.index())
        .collect()
}

#[test]
fn a_linear_sweep_states_its_swept_surf_fields_and_reads_back() {
    let ir = derived_model(example_cube(), |ir| linear_sweep(ir, [0.0, 0.6, 0.8]));
    let stream = write_transmit_stream(&ir, &profile()).expect("the sweep states a stream");
    let records = framed(&stream);
    assert_eq!(records.stop_offset(), None, "every node frames");
    let swept = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::SWEPT_SURF)
        .expect("a SWEPT_SURF node");
    let lines = indices_of(&records, crate::records::node_type::LINE);
    assert_eq!(swept.char("sense"), Some(b'+'));
    assert_eq!(swept.pointer("section"), Some(lines[0]));
    assert_eq!(swept.vector("sweep"), Some([0.0, 0.6, 0.8]));
    assert_eq!(swept.is_null("scale"), Some(true));
    let [read] = read_back(&stream).swept_surfaces()[..] else {
        panic!("one swept surface reads back");
    };
    assert_eq!(read.xmt, swept.index());
    assert_eq!(read.section, lines[0]);
    assert_eq!(
        *read.direction.as_raw(),
        cadmpeg_ir::math::Vector3::new(0.0, 0.6, 0.8)
    );
}

#[test]
fn an_axis_revolution_states_a_full_spun_surf_and_reads_back() {
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
    use cadmpeg_ir::math::{Point3, Vector3};
    let ir = derived_model(example_cube(), |ir| {
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                ir.geometry.curves[0].id.clone(),
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("an admitted axis"),
        )
    });
    let stream = write_transmit_stream(&ir, &profile()).expect("the spin states a stream");
    let records = framed(&stream);
    assert_eq!(records.stop_offset(), None, "every node frames");
    let spun = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::SPUN_SURF)
        .expect("a SPUN_SURF node");
    let lines = indices_of(&records, crate::records::node_type::LINE);
    assert_eq!(spun.pointer("profile"), Some(lines[0]));
    assert_eq!(spun.vector("base"), Some([1.0e-3, 2.0e-3, 3.0e-3]));
    assert_eq!(spun.vector("axis"), Some([0.0, 0.0, 1.0]));
    for limit in ["start", "end"] {
        assert_eq!(spun.is_null_vector(limit), Some(true), "{limit}");
    }
    for limit in ["start_param", "end_param", "scale"] {
        assert_eq!(spun.is_null(limit), Some(true), "{limit}");
    }
    let x_axis = spun.vector("x_axis").expect("an x_axis");
    assert!(
        (x_axis[0].hypot(x_axis[1]).hypot(x_axis[2]) - 1.0).abs() <= DERIVED_UNIT_LENGTH_TOLERANCE
    );
    assert_eq!(x_axis[2], 0.0, "the x_axis is perpendicular to the axis");
    let [read] = read_back(&stream).spun_surfaces()[..] else {
        panic!("one spun surface reads back");
    };
    assert_eq!(read.profile, lines[0]);
    assert_eq!(read.base, [1.0e-3, 2.0e-3, 3.0e-3]);
    assert_eq!(*read.axis.as_raw(), Vector3::new(0.0, 0.0, 1.0));
    assert!(read.full_revolution);
}

#[test]
fn an_offset_of_an_axis_revolution_states_the_distance_along_the_profile_then_angle_normal() {
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
    use cadmpeg_ir::math::{Point3, Vector3};
    let revolution = derived_model(example_cube(), |ir| {
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                ir.geometry.curves[0].id.clone(),
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("an admitted axis"),
        )
    });
    let ir = derived_model(revolution, |ir| {
        offset(
            ir.geometry
                .surfaces
                .last()
                .expect("the revolution")
                .id
                .clone(),
            2.0,
            None,
            true,
        )
    });
    let stream = write_transmit_stream(&ir, &profile()).expect("the offset states a stream");
    let read = read_back(&stream).offset_surfaces();
    let [offset] = read.as_slice() else {
        panic!("one offset surface reads back");
    };
    assert!(
        (offset.state.distance().get() + 2.0).abs() <= METRE_ROUND_TRIP_TOLERANCE,
        "{}",
        offset.state.distance().get()
    );
}

#[test]
fn a_face_on_an_axis_revolution_states_the_sense_against_the_profile_then_angle_normal() {
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::Sense;
    let revolution = derived_model(example_cube(), |ir| {
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                ir.geometry.curves[0].id.clone(),
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("an admitted axis"),
        )
    });
    let mut ir = derived_model(revolution, |ir| {
        offset(
            ir.geometry
                .surfaces
                .last()
                .expect("the revolution")
                .id
                .clone(),
            2.0,
            None,
            true,
        )
    });
    let count = ir.geometry.surfaces.len();
    let spun = ir.geometry.surfaces[count - 2].id.clone();
    let offset_surface = ir.geometry.surfaces[count - 1].id.clone();
    let plane_sense = ir.geometry.faces[2].sense;
    ir.geometry.faces[0].surface = spun;
    ir.geometry.faces[0].sense = Sense::Forward;
    ir.geometry.faces[1].surface = offset_surface;
    ir.geometry.faces[1].sense = Sense::Reversed;
    let stream = write_transmit_stream(&ir, &profile()).expect("the faces state a stream");
    let records = framed(&stream);
    let faces: Vec<u8> = records
        .nodes()
        .filter(|node| node.kind() == crate::records::node_type::FACE)
        .map(|node| node.char("sense").expect("a FACE sense"))
        .collect();
    let stated = |sense: Sense| match sense {
        Sense::Forward => b'+',
        Sense::Reversed => b'-',
    };
    assert_eq!(
        faces[0], b'-',
        "a forward model face is reversed against the spun normal"
    );
    assert_eq!(
        faces[1], b'+',
        "the offset of a revolution inherits its transposed normal"
    );
    assert_eq!(faces[2], stated(plane_sense));
    let graph = read_back(&stream);
    let face_nodes: Vec<_> = graph
        .of_kind(crate::xt::node_kind::NodeKind::Face)
        .collect();
    for (node, model) in face_nodes.iter().zip([Sense::Forward, Sense::Reversed]) {
        let fields = node.face_fields().expect("FACE fields");
        assert_eq!(crate::xt::project::face_sense(&graph, &fields), model);
    }
}

#[test]
fn an_offset_of_a_derived_surface_states_its_offset_surf_fields_and_reads_back() {
    let ir = derived_model(example_cube(), |ir| linear_sweep(ir, [0.0, 0.0, 1.0]));
    let swept = ir.geometry.surfaces.last().expect("the sweep").id.clone();
    let ir = derived_model(ir, |_| offset(swept, -2.5, None, true));
    let stream = write_transmit_stream(&ir, &profile()).expect("the offset states a stream");
    let records = framed(&stream);
    assert_eq!(records.stop_offset(), None, "every node frames");
    let node = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::OFFSET_SURF)
        .expect("an OFFSET_SURF node");
    let [sweep] = indices_of(&records, crate::records::node_type::SWEPT_SURF)[..] else {
        panic!("one SWEPT_SURF node");
    };
    assert_eq!(node.char("check"), Some(b'U'));
    assert_eq!(node.logical("true_offset"), Some(false));
    assert_eq!(node.pointer("surface"), Some(sweep));
    assert_eq!(node.real("offset"), Some(-2.5e-3));
    assert_eq!(node.is_null("scale"), Some(true));
    let [read] = read_back(&stream).offset_surfaces()[..] else {
        panic!("one offset surface reads back");
    };
    assert_eq!(read.state.support(), sweep);
    assert!((read.state.distance().get() + 2.5).abs() <= METRE_ROUND_TRIP_TOLERANCE);
}

#[test]
fn an_offset_with_a_parameter_sense_is_refused() {
    let ir = derived_model(example_cube(), |ir| {
        offset(ir.geometry.surfaces[0].id.clone(), 1.0, Some(1), true)
    });
    let error = write_transmit_stream(&ir, &profile())
        .expect_err("an OFFSET_SURF states no parameter sense");
    assert!(
        matches!(error, cadmpeg_core::CodecError::NotImplemented(ref detail) if detail.contains("parameter sense")),
        "{error}"
    );
}

#[test]
fn a_surface_curve_on_a_swept_surface_names_its_swept_surf() {
    use cadmpeg_ir::geometry::{ProceduralSurface, SurfaceGeometry};
    let mut ir = surface_curve_model([0.0, 2.0]);
    let support = ir
        .geometry
        .procedural_curves
        .iter()
        .find_map(|procedural| match procedural.definition() {
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::SurfaceCurve {
                family:
                    cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily::Parametric {
                        context, ..
                    },
                ..
            } => context.sides()[0].surface.clone(),
            _ => None,
        })
        .expect("the surface-curve support");
    let construction = cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:model:swept#support")
        .expect("identity grammar");
    let sweep = linear_sweep(&ir, [0.0, 0.0, 1.0]);
    ir.geometry
        .procedural_surfaces
        .push(ProceduralSurface::new(construction.clone(), sweep, None));
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == support)
        .expect("the support surface")
        .geometry = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    let stream = write_transmit_stream(&ir, &profile()).expect("the surface curve states a stream");
    let records = framed(&stream);
    let [swept] = indices_of(&records, crate::records::node_type::SWEPT_SURF)[..] else {
        panic!("one SWEPT_SURF node");
    };
    let surface_curve = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::SP_CURVE)
        .expect("an SP_CURVE node");
    assert_eq!(surface_curve.pointer("surface"), Some(swept));
}

#[test]
fn a_curved_open_pcurve_range_beyond_its_domain_states_the_decoded_trim() {
    let stream = write_transmit_stream(&surface_curve_model_with([0.5, 2.5], false, 2), &profile())
        .expect("the trim interval is written as decoded");
    let records = framed(&stream);
    let trim = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::TRIMMED_CURVE)
        .expect("a TRIMMED_CURVE node");
    let parameters = [trim.real("parm_1"), trim.real("parm_2")];
    assert_eq!(parameters, [Some(0.5), Some(2.5)]);
}

#[test]
fn a_pcurve_range_that_rounds_to_its_domain_states_no_fin_trim() {
    use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs};
    use cadmpeg_ir::topology::PcurveUse;
    let first = 0.002_246_298_688_154_65;
    let last = 0.006_651_311_647_801_833;
    let pcurve = |range: [f64; 2]| Pcurve {
        id: cadmpeg_ir::ids::PcurveId::mint("test:model:pcurve#chart").expect("identity grammar"),
        geometry: PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                1,
                vec![first, first, last, last],
                vec![
                    cadmpeg_ir::math::Point2::new(0.0, 0.0),
                    cadmpeg_ir::math::Point2::new(1.0, 0.0),
                ],
                None,
                false,
            )
            .expect("degree-1 pcurve"),
        },
        metadata: PcurveMetadata::general(
            None,
            Some(cadmpeg_ir::scalar::FiniteVector::new(range).expect("finite range")),
            None,
        ),
    };
    let use_ = PcurveUse::new(
        cadmpeg_ir::ids::PcurveId::mint("test:model:pcurve#chart").expect("identity grammar"),
    );
    let rounded = pcurve([first, last - last * f64::EPSILON]);
    assert_eq!(super::use_interval(&use_, Some(&rounded)), None);
    let narrower = [first, 0.5 * (first + last)];
    assert_eq!(
        super::use_interval(&use_, Some(&pcurve(narrower))),
        Some(narrower)
    );
}

mod offset_fixture;
mod offset_sense;
mod sweep_vector;
mod swept_sense;

#[test]
fn spun_profile_limits_read_back_as_profile_parameters() {
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::IncreasingParameterInterval;
    let half = std::f64::consts::FRAC_PI_2;
    for range in [None, Some([-half, half]), Some([0.0, std::f64::consts::PI])] {
        let mut ir = example_cube();
        ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .unwrap(),
        ));
        ir.geometry.curves[0].parameter_range =
            range.map(|range| IncreasingParameterInterval::new(range).unwrap());
        let ir = derived_model(ir, |ir| {
            ProceduralSurfaceDefinition::AxisRevolution(
                AxisRevolutionSurfaceConstruction::try_new(
                    ir.geometry.curves[0].id.clone(),
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            )
        });
        let stream = write_transmit_stream(&ir, &profile()).unwrap();
        let graph = read_back(&stream);
        let [spun] = graph.spun_surfaces()[..] else {
            panic!("one spun surface");
        };
        assert_eq!(spun.profile_range, range);
        assert_eq!(spun.full_revolution, range.is_none());
        let records = framed(&stream);
        let node = records
            .nodes()
            .find(|node| node.kind() == crate::records::node_type::SPUN_SURF)
            .unwrap();
        if range.is_none() {
            assert_eq!(node.is_null("start_param"), Some(true));
            assert_eq!(node.is_null("end_param"), Some(true));
            assert_eq!(node.is_null_vector("start"), Some(true));
            assert_eq!(node.is_null_vector("end"), Some(true));
        } else {
            let start = node.vector("start").unwrap();
            let end = node.vector("end").unwrap();
            for point in [start, end] {
                assert!((point[0].hypot(point[2]) - 0.005).abs() < 1.0e-12);
                assert_eq!(point[1], 0.0);
            }
        }
    }
}

#[test]
fn a_trim_end_that_nothing_places_holds_null_reals() {
    let known = cadmpeg_ir::math::Point3::new(1000.0, 0.0, 0.0);
    let ends = super::TrimEnds::new([0.0, 1.0], [Some(known), None], None, &profile());
    assert_eq!(ends.points, [[1.0, 0.0, 0.0], [super::NULL_REAL; 3]]);
    let ends = super::TrimEnds::new([0.0, 1.0], [None, None], Some([known; 2]), &profile());
    assert_eq!(ends.points, [[1.0, 0.0, 0.0]; 2]);
}

#[test]
fn bounded_edge_on_polyline_writes_untrimmed_polyline_and_reads_back() {
    use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples, PolylineVertex};
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::topology::EdgeCarrier;

    let mut ir = example_cube();
    let id = CurveId::mint("test:model:curve#trimmed_polyline").expect("identity grammar");
    let polyline = PolylineCurve::new(
        PolylineSamples::Parameterized {
            vertices: vec![
                PolylineVertex {
                    parameter: 0.0,
                    point: Point3::new(0.0, 0.0, 0.0),
                },
                PolylineVertex {
                    parameter: 1.0,
                    point: Point3::new(1.0, 0.0, 0.0),
                },
                PolylineVertex {
                    parameter: 2.0,
                    point: Point3::new(2.0, 0.0, 0.0),
                },
            ]
            .try_into()
            .expect("polyline samples"),
        },
        0.0,
    )
    .expect("valid polyline");
    ir.geometry.curves.push(Curve::new(
        id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline)),
    ));
    ir.geometry.edges[0].carrier = EdgeCarrier::new(Some(id), Some([0.0, 1.0])).expect("bounded");
    let stream = write_transmit_stream(&ir, &profile()).expect("polyline stream");
    let records = framed(&stream);
    let [polyline_index] = indices_of(&records, crate::records::node_type::POLYLINE)[..] else {
        panic!("one POLYLINE node");
    };
    assert!(
        !records.nodes().any(|node| {
            node.kind() == crate::records::node_type::TRIMMED_CURVE
                && node.pointer("basis_curve") == Some(polyline_index)
        }),
        "must not emit undocumented TRIMMED_CURVE over POLYLINE"
    );
    assert!(
        records.nodes().any(|node| {
            node.kind() == crate::records::node_type::EDGE
                && node.pointer("curve") == Some(polyline_index)
        }),
        "EDGE.curve must name the POLYLINE directly"
    );
    let graph = read_back(&stream);
    assert!(
        graph
            .trimmed_curves()
            .iter()
            .all(|trimmed| trimmed.state.basis() != polyline_index),
        "read-back graph must hold no TRIMMED_CURVE over POLYLINE"
    );
}

#[test]
fn bounded_edge_on_surface_curve_states_a_trimmed_curve() {
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::topology::EdgeCarrier;

    let mut ir = surface_curve_model([0.0, 2.0]);
    let id = CurveId::mint("test:model:crv#surface-curve").expect("identity grammar");
    ir.geometry.edges[0].carrier = EdgeCarrier::new(Some(id), Some([0.0, 1.0])).expect("bounded");
    let stream = write_transmit_stream(&ir, &profile()).expect("trimmed surface curve stream");
    let records = framed(&stream);
    let [sp_curve] = indices_of(&records, crate::records::node_type::SP_CURVE)[..] else {
        panic!("one SP_CURVE node");
    };
    let trim = records
        .nodes()
        .find(|node| {
            node.kind() == crate::records::node_type::TRIMMED_CURVE
                && node.pointer("basis_curve") == Some(sp_curve)
        })
        .expect("bounded edge on a surface curve must emit a TRIMMED_CURVE over it");
    assert_eq!(
        [trim.real("parm_1"), trim.real("parm_2")],
        [Some(0.0), Some(1.0)]
    );
    let graph = read_back(&stream);
    assert!(graph
        .trimmed_curves()
        .iter()
        .any(|trimmed| trimmed.state.basis() == sp_curve));
}

#[test]
fn bounded_edge_on_trimmed_surface_curve_reads_back() {
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::topology::EdgeCarrier;

    let mut ir = surface_curve_model([0.0, 1.5]);
    let id = CurveId::mint("test:model:crv#surface-curve").expect("identity grammar");
    ir.geometry.edges[0].carrier = EdgeCarrier::new(Some(id), Some([0.25, 1.25])).expect("bounded");
    let stream = write_transmit_stream(&ir, &profile()).expect("nested trimmed surface curve");
    let records = framed(&stream);
    let [sp_curve] = indices_of(&records, crate::records::node_type::SP_CURVE)[..] else {
        panic!("one SP_CURVE node");
    };
    let graph = read_back(&stream);
    let inner = graph
        .trimmed_curves()
        .into_iter()
        .find(|trimmed| trimmed.state.basis() == sp_curve)
        .expect("inner TRIMMED_CURVE over SP_CURVE");
    let inner_xmt = inner.xmt;
    let inner_params = records
        .nodes()
        .find(|node| node.index() == inner_xmt)
        .expect("inner node");
    assert_eq!(
        [inner_params.real("parm_1"), inner_params.real("parm_2")],
        [Some(0.0), Some(1.5)]
    );
    let outer = graph
        .trimmed_curves()
        .into_iter()
        .find(|trimmed| trimmed.state.basis() == inner_xmt)
        .expect("outer TRIMMED_CURVE over inner TRIMMED_CURVE");
    let outer_params = records
        .nodes()
        .find(|node| node.index() == outer.xmt)
        .expect("outer node");
    assert_eq!(
        [outer_params.real("parm_1"), outer_params.real("parm_2")],
        [Some(0.25), Some(1.25)]
    );
    assert!(
        records.nodes().any(|node| {
            node.kind() == crate::records::node_type::EDGE
                && node.pointer("curve") == Some(outer.xmt)
        }),
        "EDGE.curve must name the outer TRIMMED_CURVE"
    );
}

#[test]
fn a_curve_with_a_tiny_valid_weight_writes_its_homogeneous_poles() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::Point3;

    let mut ir = example_cube();
    let tiny = 1.0e-20_f64;
    let nurbs = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1000.0, 0.0, 0.0)],
        Some(vec![tiny, tiny]),
        false,
    )
    .expect("valid tiny-weight NURBS curve");
    ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs));
    let stream = write_transmit_stream(&ir, &profile()).expect("tiny weight curve must write");
    let graph = read_back(&stream);
    let [b_curve] = indices_of(&framed(&stream), crate::records::node_type::B_CURVE)[..] else {
        panic!("one B_CURVE node");
    };
    assert!(graph
        .get(crate::xt::node_kind::NodeKind::BCurve, b_curve)
        .is_some());
}

#[test]
fn two_region_body_links_sibling_regions() {
    use cadmpeg_ir::ids::{RegionId, ShellId};
    use cadmpeg_ir::topology::{Region, Shell};

    let mut ir = example_cube();
    let body = ir.geometry.bodies[0].id.clone();
    let second = RegionId::mint("test:model:region#second").expect("identity grammar");
    let shell = ShellId::mint("test:model:shell#second").expect("identity grammar");
    ir.geometry
        .shells
        .push(Shell::new(shell.clone(), second.clone()));
    ir.geometry
        .regions
        .push(Region::new(second, body, vec![shell]));
    let stream = write_transmit_stream(&ir, &profile()).expect("two-region stream");
    let records = framed(&stream);
    let regions: Vec<_> = records
        .nodes()
        .filter(|node| node.kind() == crate::records::node_type::REGION)
        .collect();
    assert!(regions.len() >= 2);
    let ids: std::collections::BTreeSet<_> = regions
        .iter()
        .map(crate::records::primary::node::Node::index)
        .collect();
    let linked = regions.iter().any(|node| {
        let next = node.pointer("next");
        let prev = node.pointer("previous");
        next.is_some_and(|n| n != 1 && ids.contains(&n))
            || prev.is_some_and(|p| p != 1 && ids.contains(&p))
    });
    assert!(linked, "sibling regions must be linked in the REGION chain");
}
