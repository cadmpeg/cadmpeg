// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata,
};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::Point2;

use super::{line_span_on_nurbs, surface_point, vertex_parameter, UseIntervals};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;

const EPS_DERIVED_PARAMETER: f64 = 1.0e-9;

const RESOLUTION: f64 = 1.0e-5;

fn uses(ir: &CadIr) -> UseIntervals<'_, 'static, 'static> {
    UseIntervals::new(ir, EvaluationAdmission::Standard, RESOLUTION)
}

fn first_coedge_ends(ir: &CadIr) -> [Point2; 2] {
    let model = uses(ir);
    let coedge = &ir.geometry.coedges[0];
    let surface = model.face_surface(coedge).expect("the face surface");
    let edge = ir
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id == coedge.edge)
        .expect("the coedge edge");
    let ends = edge.ends.as_ref().expect("the edge vertices");
    [&ends.start, &ends.end].map(|vertex| {
        let (position, _) = model.vertex(vertex).expect("the vertex position");
        cadmpeg_ir::eval::analytic_surface_parameters(&surface.geometry, position)
            .expect("surface parameters")
            .get()
    })
}

fn pcurve(geometry: PcurveGeometry) -> Pcurve {
    Pcurve {
        id: PcurveId::mint("test:model:pcurve#extent").expect("identity grammar"),
        geometry,
        metadata: PcurveMetadata::default(),
    }
}

fn close(left: [f64; 2], right: [f64; 2]) -> bool {
    left.iter()
        .zip(right)
        .all(|(left, right)| (left - right).abs() <= EPS_DERIVED_PARAMETER)
}

#[test]
fn an_unranged_line_pcurve_takes_the_parameters_of_its_edge_vertices() {
    let ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let [start, end] = first_coedge_ends(&ir);
    let direction = Point2::new(end.u - start.u, end.v - start.v);
    let origin = Point2::new(start.u + 7.0 * direction.u, start.v + 7.0 * direction.v);
    let line = pcurve(PcurveGeometry::Line(
        LinePcurve::try_new(origin, direction).expect("a line pcurve"),
    ));
    let interval = uses(&ir)
        .use_interval(&ir.geometry.coedges[0], &line)
        .expect("the evaluation completes")
        .expect("the vertices bound the line");
    assert!(close(interval, [-7.0, -6.0]), "{interval:?}");
}

#[test]
fn an_unranged_circle_pcurve_on_a_closed_edge_takes_one_turn() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let [start, _] = first_coedge_ends(&ir);
    let circle = pcurve(PcurveGeometry::Circle(
        CirclePcurve::try_new(
            Point2::new(start.u - 2.0, start.v),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            2.0,
        )
        .expect("a circle pcurve"),
    ));
    let edge_id = ir.geometry.coedges[0].edge.clone();
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id == edge_id)
        .expect("the coedge edge");
    let start = edge.start().unwrap().clone();
    edge.ends = Some(cadmpeg_ir::topology::EdgeEnds::new(start.clone(), start));
    if let Some(curve) = edge.curve().cloned() {
        edge.carrier = cadmpeg_ir::topology::EdgeCarrier::Curve(curve);
    }
    let interval = uses(&ir)
        .use_interval(&ir.geometry.coedges[0], &circle)
        .expect("the evaluation completes")
        .expect("the vertex bounds one turn");
    assert!(
        close(interval, [0.0, std::f64::consts::TAU]),
        "{interval:?}"
    );
}

fn circle_edge_cube() -> CadIr {
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let surface = uses(&ir)
        .face_surface(&ir.geometry.coedges[0])
        .expect("the face surface");
    let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.geometry.solved() else {
        panic!("the cube has plane faces");
    };
    let circle = CircleCurve::try_new(
        plane.origin().get(),
        *plane.frame().axis().as_raw(),
        *plane.frame().reference().as_raw(),
        2.0,
    )
    .expect("a circle");
    let id = cadmpeg_ir::ids::CurveId::mint("test:model:curve#circle").expect("identity grammar");
    ir.geometry.curves.push(Curve::new(
        id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
    ));
    let edge_id = ir.geometry.coedges[0].edge.clone();
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id == edge_id)
        .expect("the coedge edge");
    let start = edge.start().expect("the start vertex").clone();
    edge.ends = Some(cadmpeg_ir::topology::EdgeEnds::new(start.clone(), start));
    edge.carrier = cadmpeg_ir::topology::EdgeCarrier::Curve(id);
    ir
}

#[test]
fn a_use_on_a_closed_edge_takes_the_sense_in_which_its_pcurve_turns() {
    let ir = circle_edge_cube();
    let coedge = &ir.geometry.coedges[0];
    let turn = [0.0, std::f64::consts::TAU];
    for (first_axis, sense) in [(1.0, coedge.sense), (-1.0, coedge.sense.reversed())] {
        let circle = pcurve(PcurveGeometry::Circle(
            CirclePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(0.0, first_axis),
                Point2::new(-1.0, 0.0),
                2.0,
            )
            .expect("a circle pcurve"),
        ));
        assert_eq!(
            uses(&ir)
                .use_sense(coedge, &circle, turn)
                .expect("the evaluation completes"),
            Some(sense)
        );
        let directed = uses(&ir)
            .directed(coedge, &circle, turn)
            .expect("the evaluation completes")
            .expect("a direction")
            .endpoints();
        let expected = match sense {
            cadmpeg_ir::topology::Sense::Forward => turn,
            cadmpeg_ir::topology::Sense::Reversed => [turn[1], turn[0]],
        };
        assert!(close(directed, expected), "{directed:?}");
    }
}

fn move_vertex(ir: &mut CadIr, end: usize, position: cadmpeg_ir::math::Point3) {
    let edge_id = ir.geometry.coedges[0].edge.clone();
    let edges = &ir.geometry.edges;
    let edge = edges.iter().find(|edge| edge.id == edge_id);
    let ends = edge.and_then(|edge| edge.ends.as_ref()).expect("the ends");
    let vertex = [&ends.start, &ends.end][end];
    let vertices = &ir.geometry.vertices;
    let vertex = vertices.iter().find(|row| row.id == *vertex);
    let point = vertex.expect("the vertex").point.clone();
    let points = &mut ir.geometry.points;
    let point = points.iter_mut().find(|row| row.id == point);
    let position = cadmpeg_ir::scalar::FinitePoint3::new(position).expect("a finite point");
    point.expect("the vertex point").set_position(position);
}

#[test]
fn a_ring_between_two_vertices_at_one_place_takes_the_sense_in_which_it_turns() {
    let mut ir = circle_edge_cube();
    let vertices = ir.geometry.vertices.iter().map(|vertex| vertex.id.clone());
    let [first, second] = [0, 1].map(|place| vertices.clone().nth(place).expect("a vertex"));
    let edge_id = ir.geometry.coedges[0].edge.clone();
    let edges = &mut ir.geometry.edges;
    let edge = edges.iter_mut().find(|edge| edge.id == edge_id);
    edge.expect("the coedge edge").ends = Some(cadmpeg_ir::topology::EdgeEnds::new(first, second));
    let turn = [0.0, std::f64::consts::TAU];
    let circle = pcurve(PcurveGeometry::Circle(
        CirclePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            2.0,
        )
        .expect("a circle pcurve"),
    ));
    let coedge = ir.geometry.coedges[0].clone();
    let [before, after] = {
        let model = uses(&ir);
        let surface = model.face_surface(&coedge).expect("the face surface");
        [-0.05, 0.02].map(|share| {
            surface_point(
                EvaluationAdmission::Standard,
                surface,
                &circle.geometry,
                share * RESOLUTION,
            )
            .expect("the evaluation completes")
            .expect("a point")
        })
    };
    move_vertex(&mut ir, 0, before);
    move_vertex(&mut ir, 1, after);
    let ends = [0.01 * RESOLUTION, turn[1] - 0.01 * RESOLUTION];
    assert_eq!(
        uses(&ir)
            .use_sense(&coedge, &circle, ends)
            .expect("the evaluation completes"),
        Some(coedge.sense)
    );
}

#[test]
fn a_use_on_an_open_edge_takes_the_order_of_its_ends() {
    let ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let coedge = &ir.geometry.coedges[0];
    let [start, end] = first_coedge_ends(&ir);
    let half = Point2::new(f64::midpoint(start.u, end.u), f64::midpoint(start.v, end.v));
    let sense = |ends| {
        uses(&ir)
            .use_sense(coedge, &spline(ends, [3.0, 5.0]), [3.0, 5.0])
            .expect("the evaluation completes")
    };
    assert_eq!(sense([start, end]), Some(coedge.sense));
    assert_eq!(sense([end, start]), Some(coedge.sense.reversed()));
    assert_eq!(sense([half, half]), None);
}

#[test]
fn a_chain_of_pcurves_takes_one_sense_from_its_two_ends() {
    let ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let coedge = &ir.geometry.coedges[0];
    let [start, end] = first_coedge_ends(&ir);
    let at = |share: f64| {
        Point2::new(
            start.u + share * (end.u - start.u),
            start.v + share * (end.v - start.v),
        )
    };
    let domain = [0.0, 1.0];
    let part = |from: f64, to: f64| spline([at(from), at(to)], domain);
    let along = [part(0.0, 0.75), part(0.75, 0.25), part(0.25, 1.0)];
    let against = [part(1.0, 0.25), part(0.25, 0.75), part(0.75, 0.0)];
    for (parts, sense) in [(along, coedge.sense), (against, coedge.sense.reversed())] {
        let chain = parts.each_ref().map(|part| (part, domain));
        assert_eq!(
            uses(&ir)
                .chain_sense(coedge, &chain)
                .expect("the evaluation completes"),
            Some(sense)
        );
        assert_eq!(
            uses(&ir)
                .use_sense(coedge, &parts[1], domain)
                .expect("the evaluation completes"),
            Some(sense.reversed())
        );
    }
}

#[test]
fn one_pcurve_of_a_chain_takes_no_interval_from_the_edge_ends() {
    let mut ir = circle_edge_cube();
    let mut chained = Vec::new();
    for name in ["first", "second"] {
        let mut part = pcurve(PcurveGeometry::Circle(
            CirclePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(0.0, 1.0),
                2.0,
            )
            .expect("a circle pcurve"),
        ));
        part.id = PcurveId::mint(format!("test:model:pcurve#{name}")).expect("identity grammar");
        chained.push(cadmpeg_ir::topology::PcurveUse::new(part.id.clone()));
        ir.geometry.pcurves.push(part);
    }
    let circle = ir.geometry.pcurves[ir.geometry.pcurves.len() - 1].clone();
    let model = uses(&ir);
    let surface = model.face_surface(&ir.geometry.coedges[0]);
    let start = surface_point(
        EvaluationAdmission::Standard,
        surface.expect("the face surface"),
        &circle.geometry,
        0.0,
    )
    .expect("the evaluation completes")
    .expect("a point");
    move_vertex(&mut ir, 0, start);
    let ranged = |ir: &CadIr| {
        uses(ir)
            .directed_range(&ir.geometry.coedges[0], &circle)
            .expect("the evaluation completes")
            .is_some()
    };
    ir.geometry.coedges[0].pcurves = chained[1..].to_vec();
    assert!(ranged(&ir), "the one curve of the edge runs a full turn");
    ir.geometry.coedges[0].pcurves = chained;
    assert!(!ranged(&ir));
}

fn spline(ends: [Point2; 2], [low, high]: [f64; 2]) -> Pcurve {
    let nurbs = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
        1,
        vec![low, low, high, high],
        ends.to_vec(),
        None,
        false,
    )
    .expect("a straight spline");
    pcurve(PcurveGeometry::Nurbs { nurbs })
}

#[test]
fn an_unranged_spline_pcurve_takes_its_domain_where_it_reaches_the_vertices() {
    let ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let coedge = &ir.geometry.coedges[0];
    let [start, end] = first_coedge_ends(&ir);
    let interval = |curve: &Pcurve| {
        uses(&ir)
            .use_interval(coedge, curve)
            .expect("the evaluation completes")
    };
    let whole = interval(&spline([end, start], [3.0, 5.0])).expect("the domain reaches both");
    assert!(close(whole, [3.0, 5.0]), "{whole:?}");
    let half = Point2::new(f64::midpoint(start.u, end.u), f64::midpoint(start.v, end.v));
    assert_eq!(interval(&spline([start, half], [3.0, 5.0])), None);
}

#[test]
fn a_pcurve_on_another_surface_than_the_face_takes_no_range() {
    let ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let coedge = &ir.geometry.coedges[0];
    let mut curve = spline(first_coedge_ends(&ir), [0.0, 1.0]);
    let directed = |curve: &Pcurve| {
        uses(&ir)
            .directed_range(coedge, curve)
            .expect("the evaluation completes")
    };
    assert!(directed(&curve).is_some());
    let face = uses(&ir).face_surface(coedge).expect("the face surface");
    let other = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id != face.id)
        .expect("another surface");
    let mut form = cadmpeg_ir::geometry::pcurve::PcurveGeneralForm::new(None, None, None);
    form.support_surface = Some(other.id.clone());
    curve.metadata = PcurveMetadata::General { form };
    assert!(directed(&curve).is_none());
}

#[test]
fn a_line_pcurve_reaches_its_vertices_within_the_resolution() {
    let ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let [start, end] = first_coedge_ends(&ir);
    let direction = Point2::new(end.u - start.u, end.v - start.v);
    let length = direction.u.hypot(direction.v);
    for (offset, reached) in [(0.5 * RESOLUTION, true), (2.0 * RESOLUTION, false)] {
        let origin = Point2::new(
            start.u - offset * direction.v / length,
            start.v + offset * direction.u / length,
        );
        let line = pcurve(PcurveGeometry::Line(
            LinePcurve::try_new(origin, direction).expect("a line pcurve"),
        ));
        let interval = uses(&ir)
            .use_interval(&ir.geometry.coedges[0], &line)
            .expect("the evaluation completes");
        assert_eq!(
            interval.is_some_and(|interval| close(interval, [0.0, 1.0])),
            reached,
            "{interval:?}"
        );
    }
}

#[test]
fn a_vertex_parameter_on_a_plane_takes_no_period_lift() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};

    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("a plane"),
    ));
    let slope = 0.1 * RESOLUTION;
    let across = std::f64::consts::TAU * slope;
    let line = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, slope)).expect("a line pcurve"),
    );
    let parameter = vertex_parameter(
        EvaluationAdmission::Standard,
        &plane,
        &line,
        Point3::new(1.0, slope + across, 0.0),
    )
    .expect("the evaluation completes")
    .expect("a parameter");
    assert!(
        (parameter - 1.0).abs() <= EPS_DERIVED_PARAMETER,
        "{parameter}"
    );
}

fn folded_sheet_line_cube(ends: [f64; 2]) -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::topology::{EdgeCarrier, PcurveUse};

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let rows = (0..2)
        .map(|u| {
            [0.25, -0.25, 0.25]
                .map(|y| Point3::new(f64::from(u), y, 0.0))
                .to_vec()
        })
        .collect();
    let sheet = NurbsSurface::new(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsPoleGrid::Polynomial { rows },
        false,
    )
    .expect("a folded sheet");
    let surface = SurfaceId::mint("test:model:surf#folded-sheet").expect("identity grammar");
    ir.geometry.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(sheet)),
    ));
    let owner = ir.geometry.coedges[0].owner_loop.clone();
    let face = ir
        .geometry
        .faces
        .iter_mut()
        .find(|face| face.loops.contains(&owner))
        .expect("the coedge face");
    face.surface = surface;
    let edge_id = ir.geometry.coedges[0].edge.clone();
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id == edge_id)
        .expect("the coedge edge");
    edge.carrier = EdgeCarrier::Free;
    let vertices = [edge.start().unwrap().clone(), edge.end().unwrap().clone()];
    for (vertex, parameter) in vertices.iter().zip(ends) {
        let point = ir
            .geometry
            .vertices
            .iter()
            .find(|row| row.id == *vertex)
            .expect("the edge vertex")
            .point
            .clone();
        let position = Point3::new(parameter, (parameter - 0.5).powi(2), 0.0);
        ir.geometry
            .points
            .iter_mut()
            .find(|row| row.id == point)
            .expect("the vertex point")
            .set_position(FinitePoint3::new(position).expect("a finite point"));
    }
    let line = pcurve(PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0)).expect("a line pcurve"),
    ));
    ir.geometry.coedges[0].pcurves = vec![PcurveUse::new(line.id.clone())];
    ir.geometry.pcurves.push(line);
    ir
}

#[test]
fn a_line_pcurve_on_a_folded_sheet_takes_the_line_parameters_nearest_its_vertices() {
    let ends = [0.8, 0.95];
    let ir = folded_sheet_line_cube(ends);
    let line = ir.geometry.pcurves.last().expect("the line pcurve");
    let interval = uses(&ir)
        .use_interval(&ir.geometry.coedges[0], line)
        .expect("the evaluation completes")
        .expect("the vertices bound the line");
    assert!(close(interval, ends), "{interval:?}");
}

#[test]
fn a_line_pcurve_outside_the_knot_rectangle_takes_no_nearest_parameter() {
    let ir = folded_sheet_line_cube([0.8, 0.95]);
    let face_surface = ir.geometry.surfaces.last().expect("the folded sheet");
    let outside = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(2.0, 0.0), Point2::new(0.0, 1.0)).expect("a line pcurve"),
    );
    assert_eq!(line_span_on_nurbs(face_surface, &outside), None);
}

#[test]
fn an_unranged_spline_pcurve_reaches_vertices_inside_its_domain() {
    let ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let [start, end] = first_coedge_ends(&ir);
    let step = Point2::new(end.u - start.u, end.v - start.v);
    let spline = pcurve(PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::new(
            1,
            vec![0.0, 0.0, 3.0, 3.0],
            cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Polynomial {
                points: vec![
                    Point2::new(start.u - step.u, start.v - step.v),
                    Point2::new(end.u + step.u, end.v + step.v),
                ],
            },
            false,
        )
        .expect("a spline pcurve"),
    });
    let interval = uses(&ir)
        .use_interval(&ir.geometry.coedges[0], &spline)
        .expect("the evaluation completes")
        .expect("the vertices bound the spline");
    assert!(close(interval, [1.0, 2.0]), "{interval:?}");
}

fn trimmed(basis: Pcurve, range: [f64; 2]) -> Pcurve {
    let trim =
        cadmpeg_ir::geometry::pcurve::TrimmedPcurve::try_new(range, true, Box::new(basis.geometry))
            .expect("a trimmed pcurve");
    pcurve(PcurveGeometry::Trimmed(trim))
}

#[test]
fn a_stale_trim_does_not_hide_the_interval_of_a_line_or_a_spline() {
    let ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let [start, end] = first_coedge_ends(&ir);
    let line = pcurve(PcurveGeometry::Line(
        LinePcurve::try_new(start, Point2::new(end.u - start.u, end.v - start.v))
            .expect("a line pcurve"),
    ));
    for basis in [line, spline([start, end], [0.0, 1.0])] {
        let interval = uses(&ir)
            .use_interval(&ir.geometry.coedges[0], &trimmed(basis, [0.0, 0.5]))
            .expect("the evaluation completes")
            .expect("the vertices bound the basis");
        assert!(close(interval, [0.0, 1.0]), "{interval:?}");
    }
}

#[test]
fn an_edge_across_the_closing_point_of_a_spline_takes_no_single_interval() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let [start, end] = first_coedge_ends(&ir);
    let step = Point2::new(end.u - start.u, end.v - start.v);
    let corner = |along: f64, across: f64| {
        Point2::new(
            start.u + along * step.u - across * step.v,
            start.v + along * step.v + across * step.u,
        )
    };
    let square = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
        vec![
            corner(0.0, 0.0),
            corner(1.0, 0.0),
            corner(1.0, 1.0),
            corner(0.0, 1.0),
            corner(0.0, 0.0),
        ],
        None,
        false,
    )
    .expect("a closed spline");
    let square = pcurve(PcurveGeometry::Nurbs { nurbs: square });
    let surface = uses(&ir)
        .face_surface(&ir.geometry.coedges[0])
        .expect("the face surface")
        .clone();
    for (end, parameter) in [(0, 0.5), (1, 3.5)] {
        let at = surface_point(
            EvaluationAdmission::Standard,
            &surface,
            &square.geometry,
            parameter,
        )
        .expect("the evaluation completes")
        .expect("a point");
        move_vertex(&mut ir, end, at);
    }
    let edge_id = ir.geometry.coedges[0].edge.clone();
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id == edge_id)
        .expect("the coedge edge");
    edge.carrier = cadmpeg_ir::topology::EdgeCarrier::Free;
    assert_eq!(
        uses(&ir)
            .use_interval(&ir.geometry.coedges[0], &square)
            .expect("the evaluation completes"),
        None
    );
}
