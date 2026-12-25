// SPDX-License-Identifier: Apache-2.0
use crate::geometry::pcurve::{CirclePcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use crate::ids::PcurveId;
use crate::math::Point2;

use super::UseIntervals;
use crate::document::CadIr;
use crate::eval::admission::EvaluationAdmission;

/// The largest parameter error of an interval derived from closed forms.
const EPS_DERIVED_PARAMETER: f64 = 1.0e-9;

/// The resolution of the target of these tests.
const RESOLUTION: f64 = 1.0e-5;

fn uses(ir: &CadIr) -> UseIntervals<'_, 'static, 'static> {
    UseIntervals::new(ir, EvaluationAdmission::Standard, RESOLUTION)
}

/// The surface parameters of the start and the end of the first coedge's edge.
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
        crate::eval::analytic_surface_parameters(&surface.geometry, position)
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
    let ir = crate::examples::unit_cube().expect("the example cube");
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
    let mut ir = crate::examples::unit_cube().expect("the example cube");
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
    edge.ends = Some(crate::topology::EdgeEnds::new(start.clone(), start));
    if let Some(curve) = edge.curve().cloned() {
        edge.carrier = crate::topology::EdgeCarrier::Curve(curve);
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

/// The cube whose first coedge has a closed edge on a circle in the face plane
/// that turns about the plane normal.
fn circle_edge_cube() -> CadIr {
    use crate::geometry::analytic::CircleCurve;
    use crate::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};

    let mut ir = crate::examples::unit_cube().expect("the example cube");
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
    let id = crate::ids::CurveId::mint("test:model:curve#circle").expect("identity grammar");
    ir.geometry.curves.push(Curve {
        id: id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        parameter_range: None,
        source_object: None,
    });
    let edge_id = ir.geometry.coedges[0].edge.clone();
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id == edge_id)
        .expect("the coedge edge");
    let start = edge.start().expect("the start vertex").clone();
    edge.ends = Some(crate::topology::EdgeEnds::new(start.clone(), start));
    edge.carrier = crate::topology::EdgeCarrier::Curve(id);
    ir
}

/// The pcurve of a closed edge starts a quarter turn after the edge, so only
/// the sense in which it turns states the direction of the use.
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
            crate::topology::Sense::Forward => turn,
            crate::topology::Sense::Reversed => [turn[1], turn[0]],
        };
        assert!(close(directed, expected), "{directed:?}");
    }
}

/// Moves the vertex `end` of the first coedge's edge to `position`.
fn move_vertex(ir: &mut CadIr, end: usize, position: crate::math::Point3) {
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
    let position = crate::units::FinitePoint3::new(position).expect("a finite point");
    point.expect("the vertex point").set_position(position);
}

/// The two vertices of a full circle lie within the resolution of each other,
/// so rounding decides which of them an end of the pcurve is nearer to.
#[test]
fn a_ring_between_two_vertices_at_one_place_takes_the_sense_in_which_it_turns() {
    let mut ir = circle_edge_cube();
    let vertices = ir.geometry.vertices.iter().map(|vertex| vertex.id.clone());
    let [first, second] = [0, 1].map(|place| vertices.clone().nth(place).expect("a vertex"));
    let edge_id = ir.geometry.coedges[0].edge.clone();
    let edges = &mut ir.geometry.edges;
    let edge = edges.iter_mut().find(|edge| edge.id == edge_id);
    edge.expect("the coedge edge").ends = Some(crate::topology::EdgeEnds::new(first, second));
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
            model
                .surface_point(surface, &circle.geometry, share * RESOLUTION)
                .expect("the evaluation completes")
                .expect("a point")
        })
    };
    // The pcurve starts nearer the end vertex and ends nearer the start vertex.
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

/// On an open edge the ends of the pcurve decide the sense: along the edge,
/// against it, and undecided where both ends lie as far from either vertex.
#[test]
fn a_use_on_an_open_edge_takes_the_order_of_its_ends() {
    let ir = crate::examples::unit_cube().expect("the example cube");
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

/// Three pcurves run along the edge one after the other. The middle one turns
/// back, so its own ends tell another direction than the whole chain.
#[test]
fn a_chain_of_pcurves_takes_one_sense_from_its_two_ends() {
    let ir = crate::examples::unit_cube().expect("the example cube");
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

/// One of two circle pcurves around a closed edge states no interval: a full
/// turn is that of the whole edge, not its own.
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
        chained.push(crate::topology::PcurveUse {
            pcurve: part.id.clone(),
            isoparametric: None,
            parameter_range: None,
        });
        ir.geometry.pcurves.push(part);
    }
    let circle = ir.geometry.pcurves[ir.geometry.pcurves.len() - 1].clone();
    let model = uses(&ir);
    let surface = model.face_surface(&ir.geometry.coedges[0]);
    let start = model
        .surface_point(surface.expect("the face surface"), &circle.geometry, 0.0)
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

/// The spline pcurve from `ends[0]` to `ends[1]` over the knots `domain`.
fn spline(ends: [Point2; 2], [low, high]: [f64; 2]) -> Pcurve {
    let nurbs = crate::geometry::pcurve::PcurveNurbs::from_lanes(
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
    let ir = crate::examples::unit_cube().expect("the example cube");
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
    let ir = crate::examples::unit_cube().expect("the example cube");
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
    let mut form = crate::geometry::pcurve::PcurveGeneralForm::new(None, None, None);
    form.support_surface = Some(other.id.clone());
    curve.metadata = PcurveMetadata::General { form };
    assert!(directed(&curve).is_none());
}

/// A line beside its edge takes the interval of its vertices within the
/// resolution, and none beyond it.
#[test]
fn a_line_pcurve_reaches_its_vertices_within_the_resolution() {
    let ir = crate::examples::unit_cube().expect("the example cube");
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
    use crate::geometry::analytic::PlaneSurface;
    use crate::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use crate::math::{Point3, Vector3};

    let ir = crate::examples::unit_cube().expect("the example cube");
    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("a plane"),
    ));
    // The vertex lies off the line by the across distance that a lift of u
    // by 2π cancels.
    let slope = 0.1 * RESOLUTION;
    let across = std::f64::consts::TAU * slope;
    let line = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, slope)).expect("a line pcurve"),
    );
    let parameter = uses(&ir)
        .vertex_parameter(&plane, &line, Point3::new(1.0, slope + across, 0.0))
        .expect("the evaluation completes")
        .expect("a parameter");
    assert!(
        (parameter - 1.0).abs() <= EPS_DERIVED_PARAMETER,
        "{parameter}"
    );
}

/// The cube whose first coedge lies on a B-spline sheet folded across
/// `v = 0.5`, with a line pcurve use `(t, t)` and no range. The sheet point
/// at `(u, v)` is `(u, (v - 0.5)², 0)`, so `(u, v)` and `(u, 1 - v)` share
/// each point; the edge is free and its vertices lie at the line parameters
/// `ends`.
fn folded_sheet_line_cube(ends: [f64; 2]) -> crate::document::CadIr {
    use crate::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use crate::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use crate::ids::SurfaceId;
    use crate::math::Point3;
    use crate::topology::{EdgeCarrier, PcurveUse};
    use crate::units::FinitePoint3;

    let mut ir = crate::examples::unit_cube().expect("the example cube");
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
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(sheet)),
        source_object: None,
    });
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
    ir.geometry.coedges[0].pcurves = vec![PcurveUse {
        pcurve: line.id.clone(),
        isoparametric: None,
        parameter_range: None,
    }];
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
    use crate::math::Point3;

    let ir = folded_sheet_line_cube([0.8, 0.95]);
    let face_surface = ir.geometry.surfaces.last().expect("the folded sheet");
    let outside = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(2.0, 0.0), Point2::new(0.0, 1.0)).expect("a line pcurve"),
    );
    let parameter = uses(&ir)
        .line_parameter_on_nurbs(face_surface, &outside, Point3::new(0.8, 0.09, 0.0))
        .expect("the evaluation completes");
    assert_eq!(parameter, None);
}
