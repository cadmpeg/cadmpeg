// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata,
};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::Point2;

use super::ExtentModel;
use crate::test_support::pcurve::{first_coedge_ends, offset_line_pcurve_cube};
use crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

/// The largest parameter error of an interval derived from closed forms.
const EPS_DERIVED_PARAMETER: f64 = 1.0e-9;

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
    let [start, end] = first_coedge_ends(&ir).expect("the coedge ends");
    let direction = Point2::new(end.u - start.u, end.v - start.v);
    let origin = Point2::new(start.u + 7.0 * direction.u, start.v + 7.0 * direction.v);
    let line = pcurve(PcurveGeometry::Line(
        LinePcurve::try_new(origin, direction).expect("a line pcurve"),
    ));
    let interval = ExtentModel::new(&ir)
        .use_interval(&ir.geometry.coedges[0], &line)
        .expect("the evaluation completes")
        .expect("the vertices bound the line");
    assert!(close(interval, [-7.0, -6.0]), "{interval:?}");
}

#[test]
fn an_unranged_circle_pcurve_on_a_closed_edge_takes_one_turn() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let [start, _] = first_coedge_ends(&ir).expect("the coedge ends");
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
    let interval = ExtentModel::new(&ir)
        .use_interval(&ir.geometry.coedges[0], &circle)
        .expect("the evaluation completes")
        .expect("the vertex bounds one turn");
    assert!(
        close(interval, [0.0, std::f64::consts::TAU]),
        "{interval:?}"
    );
}

/// The pcurve of a closed edge starts a quarter turn after the edge, so only
/// the sense in which it turns states the direction of the use.
#[test]
fn a_use_on_a_closed_edge_takes_the_sense_in_which_its_pcurve_turns() {
    let ir = cadmpeg_test_support::solids::solid_cylinder();
    let cap = ir
        .geometry
        .coedges
        .iter()
        .find(|coedge| coedge.id.as_str() == "test:model:coedge#side-bottom")
        .expect("the bottom circle on the side face");
    let model = ExtentModel::new(&ir);
    for (turn, sense) in [(1.0, cap.sense), (-1.0, cap.sense.reversed())] {
        let line = pcurve(PcurveGeometry::Line(
            LinePcurve::try_new(
                Point2::new(std::f64::consts::FRAC_PI_2, 0.0),
                Point2::new(turn, 0.0),
            )
            .expect("a line pcurve"),
        ));
        assert_eq!(
            model
                .use_sense(cap, &line, [0.0, std::f64::consts::TAU])
                .expect("the evaluation completes"),
            Some(sense)
        );
    }
}

#[test]
fn a_line_pcurve_within_the_reader_resolution_of_its_vertices_takes_their_parameters() {
    let ir = offset_line_pcurve_cube(0.5 * LINEAR_RESOLUTION_MM).expect("the pcurve fixture");
    let interval = ExtentModel::new(&ir)
        .use_interval(&ir.geometry.coedges[0], &ir.geometry.pcurves[0])
        .expect("the evaluation completes")
        .expect("the reader admits the vertex distance");
    assert!(close(interval, [0.0, 1.0]), "{interval:?}");
}

#[test]
fn a_line_pcurve_beyond_the_reader_resolution_of_its_vertices_takes_no_interval() {
    let ir = offset_line_pcurve_cube(2.0 * LINEAR_RESOLUTION_MM).expect("the pcurve fixture");
    let interval = ExtentModel::new(&ir)
        .use_interval(&ir.geometry.coedges[0], &ir.geometry.pcurves[0])
        .expect("the evaluation completes");
    assert_eq!(interval, None);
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
    // The vertex lies off the line by the across distance that a lift of u
    // by 2π cancels.
    let slope = 0.1 * LINEAR_RESOLUTION_MM;
    let across = std::f64::consts::TAU * slope;
    let line = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, slope)).expect("a line pcurve"),
    );
    let parameter = super::vertex_parameter(&plane, &line, Point3::new(1.0, slope + across, 0.0))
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
fn folded_sheet_line_cube(ends: [f64; 2]) -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::topology::{EdgeCarrier, PcurveUse};
    use cadmpeg_ir::units::FinitePoint3;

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
    let interval = ExtentModel::new(&ir)
        .use_interval(&ir.geometry.coedges[0], line)
        .expect("the evaluation completes")
        .expect("the vertices bound the line");
    assert!(close(interval, ends), "{interval:?}");
}

#[test]
fn a_line_pcurve_outside_the_knot_rectangle_takes_no_nearest_parameter() {
    use cadmpeg_ir::math::Point3;

    let ir = folded_sheet_line_cube([0.8, 0.95]);
    let face_surface = ir.geometry.surfaces.last().expect("the folded sheet");
    let outside = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(2.0, 0.0), Point2::new(0.0, 1.0)).expect("a line pcurve"),
    );
    let parameter =
        super::line_parameter_on_nurbs(face_surface, &outside, Point3::new(0.8, 0.09, 0.0))
            .expect("the evaluation completes");
    assert_eq!(parameter, None);
}
