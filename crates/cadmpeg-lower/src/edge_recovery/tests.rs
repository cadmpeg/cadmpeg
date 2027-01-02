// SPDX-License-Identifier: Apache-2.0

use super::recover_edge_curves;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::pcurve::{
    LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::ParameterInterval;
use cadmpeg_ir::topology::{CoedgeUseCurve, EdgeCarrier, PcurveUse};
use cadmpeg_ir::CadIr;

fn recover(ir: &CadIr) -> super::EdgeRecovery<'_> {
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    recover_edge_curves(ir, &context).unwrap()
}

fn attach_pcurve(ir: &mut CadIr, coedge_index: usize, reverse: bool, bow: f64) {
    let coedge = &ir.geometry.coedges[coedge_index];
    let edge = ir
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id == coedge.edge)
        .unwrap();
    let at_vertex = |id: &cadmpeg_ir::ids::VertexId| {
        let vertex = ir
            .geometry
            .vertices
            .iter()
            .find(|vertex| &vertex.id == id)
            .unwrap();
        ir.geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .unwrap()
            .position()
            .get()
    };
    let first = at_vertex(&edge.ends.as_ref().unwrap().start);
    let last = at_vertex(&edge.ends.as_ref().unwrap().end);
    let lp = ir
        .geometry
        .loops
        .iter()
        .find(|lp| lp.id == coedge.owner_loop)
        .unwrap();
    let face = ir
        .geometry
        .faces
        .iter()
        .find(|face| face.id == lp.face)
        .unwrap();
    let surface = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .unwrap();
    let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.geometry.solved() else {
        panic!("cube plane")
    };
    let origin = plane.origin().get();
    let u = *plane.frame().reference().as_raw();
    let v = plane.frame().axis().as_raw().cross(u);
    let uv = |point: Point3| {
        let d = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
        Point2::new(d.dot(u), d.dot(v))
    };
    let (a, b) = if reverse {
        (uv(last), uv(first))
    } else {
        (uv(first), uv(last))
    };
    let geometry = if bow == 0.0 {
        PcurveGeometry::Line(LinePcurve::try_new(a, Point2::new(b.u - a.u, b.v - a.v)).unwrap())
    } else {
        PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::new(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                PcurveNurbsPoles::Polynomial {
                    points: vec![
                        a,
                        Point2::new(f64::midpoint(a.u, b.u), f64::midpoint(a.v, b.v) + bow),
                        b,
                    ],
                },
                false,
            )
            .unwrap(),
        }
    };
    let id = PcurveId::mint(format!("test:recovery:pcurve#{coedge_index}")).unwrap();
    ir.geometry.pcurves.push(Pcurve {
        id: id.clone(),
        geometry,
        metadata: PcurveMetadata::default(),
    });
    ir.geometry.coedges[coedge_index].pcurves.push(PcurveUse {
        parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
        ..PcurveUse::new(id)
    });
}

fn coedges_for_first_edge(ir: &CadIr) -> Vec<usize> {
    ir.geometry
        .coedges
        .iter()
        .enumerate()
        .filter_map(|(i, coedge)| (coedge.edge == ir.geometry.edges[0].id).then_some(i))
        .collect()
}

#[test]
fn recoveries_commit_in_edge_order_across_workers() {
    let mut ir = unit_cube().unwrap();
    for edge in &mut ir.geometry.edges {
        edge.carrier = EdgeCarrier::Free;
    }
    for i in 0..ir.geometry.coedges.len() {
        attach_pcurve(&mut ir, i, false, 0.0);
    }
    let run = |workers| {
        let arena = DecodeArena::new();
        let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        super::recover_with_workers(&ir, &context, workers).unwrap()
    };
    let serial = run(1);
    let parallel = run(3);
    assert_eq!(serial.recovered_edges.len(), ir.geometry.edges.len());
    assert_eq!(parallel.recovered_edges, serial.recovered_edges);
    assert_eq!(
        parallel.document.geometry.edges,
        serial.document.geometry.edges
    );
    assert_eq!(
        parallel.document.geometry.curves,
        serial.document.geometry.curves
    );
}

#[test]
fn recovers_an_existing_coedge_curve_without_changing_the_source() {
    let mut ir = unit_cube().unwrap();
    let curve = ir.geometry.edges[0].curve().unwrap().clone();
    let coedge = coedges_for_first_edge(&ir)[0];
    ir.geometry.edges[0].carrier = EdgeCarrier::Free;
    ir.geometry.coedges[coedge].use_curve = Some(CoedgeUseCurve {
        curve: curve.clone(),
        parameter_range: ParameterInterval::new([0.0, 10.0]).unwrap(),
    });
    let recovered = recover(&ir);
    assert_eq!(recovered.document.geometry.edges[0].curve(), Some(&curve));
    assert!(recovered.recovered_edges.contains(&ir.geometry.edges[0].id));
    assert!(ir.geometry.edges[0].curve().is_none());
}

#[test]
fn recovers_a_reversed_coedge_curve_in_the_edge_direction() {
    let mut ir = unit_cube().unwrap();
    let curve = ir.geometry.edges[0].curve().unwrap().clone();
    let coedge = coedges_for_first_edge(&ir)[0];
    let carrier = ir
        .geometry
        .curves
        .iter_mut()
        .find(|carrier| carrier.id == curve)
        .unwrap();
    let cadmpeg_ir::geometry::CurveGeometry::Solved(
        cadmpeg_ir::geometry::SolvedCurveGeometry::Line(line),
    ) = &mut carrier.geometry
    else {
        panic!("cube line")
    };
    line.reverse_parameterization();
    ir.geometry.edges[0].carrier = EdgeCarrier::Free;
    ir.geometry.coedges[coedge].use_curve = Some(CoedgeUseCurve {
        curve,
        parameter_range: ParameterInterval::new([-10.0, 0.0]).unwrap(),
    });
    let recovered = recover(&ir);
    let edge = &recovered.document.geometry.edges[0];
    let curve = recovered
        .document
        .geometry
        .curves
        .iter()
        .find(|curve| Some(&curve.id) == edge.curve())
        .unwrap();
    let range = edge.param_range().unwrap().get();
    let start = decode::curve_point(EvaluationAdmission::Standard, &curve.geometry, range[0])
        .unwrap()
        .get();
    let end = decode::curve_point(EvaluationAdmission::Standard, &curve.geometry, range[1])
        .unwrap()
        .get();
    assert!(start.distance(Point3::new(0.0, 0.0, 0.0)) < 1e-10);
    assert!(end.distance(Point3::new(10.0, 0.0, 0.0)) < 1e-10);
}

#[test]
fn lifts_a_planar_pcurve_in_both_parameter_directions() {
    for (reverse, explicit_range) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut ir = unit_cube().unwrap();
        let old_curve = ir.geometry.edges[0].curve().unwrap().clone();
        ir.geometry.edges[0].carrier = EdgeCarrier::Free;
        ir.geometry.curves.retain(|curve| curve.id != old_curve);
        let coedge = coedges_for_first_edge(&ir)[0];
        attach_pcurve(&mut ir, coedge, reverse, 0.0);
        if !explicit_range {
            ir.geometry.coedges[coedge].pcurves[0].parameter_range = None;
        }
        let recovered = recover(&ir);
        if !explicit_range {
            assert!(ir.geometry.coedges[coedge].pcurves[0]
                .parameter_range
                .is_none());
            assert!(recovered.document.geometry.coedges[coedge].pcurves[0]
                .parameter_range
                .is_some());
        }
        let edge = &recovered.document.geometry.edges[0];
        let curve = recovered
            .document
            .geometry
            .curves
            .iter()
            .find(|curve| Some(&curve.id) == edge.curve())
            .unwrap();
        let range = edge.param_range().unwrap().get();
        for (t, expected) in [
            (range[0], Point3::new(0.0, 0.0, 0.0)),
            (range[1], Point3::new(10.0, 0.0, 0.0)),
        ] {
            let actual = decode::curve_point(EvaluationAdmission::Standard, &curve.geometry, t)
                .unwrap()
                .get();
            assert!(actual.distance(expected) < 1e-10);
        }
        assert!(ir.geometry.edges[0].curve().is_none());
    }
}

#[test]
fn a_recovered_planar_line_range_runs_in_the_direction_of_its_coedge() {
    use cadmpeg_ir::topology::Sense;

    for (reverse, sense, expected) in [
        (false, Sense::Forward, [0.0, 1.0]),
        (true, Sense::Forward, [1.0, 0.0]),
        (false, Sense::Reversed, [1.0, 0.0]),
        (true, Sense::Reversed, [0.0, 1.0]),
    ] {
        let mut ir = unit_cube().unwrap();
        let old_curve = ir.geometry.edges[0].curve().unwrap().clone();
        ir.geometry.edges[0].carrier = EdgeCarrier::Free;
        ir.geometry.curves.retain(|curve| curve.id != old_curve);
        let coedge = coedges_for_first_edge(&ir)[0];
        ir.geometry.coedges[coedge].sense = sense;
        attach_pcurve(&mut ir, coedge, reverse, 0.0);
        ir.geometry.coedges[coedge].pcurves[0].parameter_range = None;
        let recovered = recover(&ir);
        let range = recovered.document.geometry.coedges[coedge].pcurves[0]
            .parameter_range
            .expect("a recovered range")
            .endpoints();
        assert!(
            range
                .iter()
                .zip(expected)
                .all(|(found, expected)| (found - expected).abs() < 1.0e-9),
            "{reverse} {sense:?} {range:?}"
        );
    }
}

#[test]
fn conflicting_coedge_pcurves_do_not_define_a_shared_curve() {
    let mut ir = unit_cube().unwrap();
    ir.geometry.edges[0].carrier = EdgeCarrier::Free;
    let coedges = coedges_for_first_edge(&ir);
    attach_pcurve(&mut ir, coedges[0], false, 0.0);
    attach_pcurve(&mut ir, coedges[1], false, 2.0);
    let recovered = recover(&ir);
    assert!(recovered.document.geometry.edges[0].curve().is_none());
}

#[test]
fn matching_coedges_record_that_their_agreement_was_sampled() {
    let mut ir = unit_cube().unwrap();
    ir.geometry.edges[0].carrier = EdgeCarrier::Free;
    let coedges = coedges_for_first_edge(&ir);
    attach_pcurve(&mut ir, coedges[0], false, 0.0);
    attach_pcurve(&mut ir, coedges[1], true, 0.0);
    let recovered = recover(&ir);
    assert!(recovered.document.geometry.edges[0].curve().is_some());
    assert_eq!(
        recovered.sampled.agreements,
        vec![ir.geometry.edges[0].id.clone()]
    );
}

#[test]
fn recovers_a_deeply_placed_pcurve_on_the_normal_test_stack() {
    use cadmpeg_ir::geometry::pcurve::PlacedPcurve;
    use cadmpeg_ir::geometry::MAX_GEOMETRY_NESTING;

    let mut ir = unit_cube().unwrap();
    let coedge = coedges_for_first_edge(&ir)[0];
    attach_pcurve(&mut ir, coedge, false, 0.0);
    let pcurve = ir.geometry.pcurves.last_mut().unwrap();
    let mut geometry = pcurve.geometry.clone();
    for _ in 0..MAX_GEOMETRY_NESTING - 1 {
        geometry = PcurveGeometry::Transformed(
            PlacedPcurve::try_new(
                Box::new(geometry),
                cadmpeg_ir::transform::Transform2::identity(),
            )
            .unwrap(),
        );
    }
    pcurve.geometry = geometry;
    ir.geometry.edges[0].carrier = EdgeCarrier::Free;
    let recovered = recover(&ir);
    assert_eq!(
        recovered.sampled.fits,
        vec![ir.geometry.edges[0].id.clone()]
    );
    assert!(recovered.document.geometry.edges[0].curve().is_some());
}

fn cylinder_pcurve(direction: Point2, end: Point3) -> CadIr {
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    use cadmpeg_ir::geometry::SurfaceGeometry;

    let mut ir = unit_cube().unwrap();
    let coedge = coedges_for_first_edge(&ir)[0];
    let lp = ir
        .geometry
        .loops
        .iter()
        .find(|lp| lp.id == ir.geometry.coedges[coedge].owner_loop)
        .unwrap();
    let face = ir
        .geometry
        .faces
        .iter()
        .find(|face| face.id == lp.face)
        .unwrap();
    let surface_id = face.surface.clone();
    let surface = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == surface_id)
        .unwrap();
    surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .unwrap(),
    ));
    ir.geometry.points[0]
        .set_position(cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0)).unwrap());
    ir.geometry.points[1].set_position(cadmpeg_ir::scalar::FinitePoint3::new(end).unwrap());
    let id = PcurveId::mint("test:recovery:pcurve#helix").unwrap();
    ir.geometry.pcurves.push(Pcurve {
        id: id.clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(0.0, 0.0), direction).unwrap(),
        ),
        metadata: PcurveMetadata::default(),
    });
    ir.geometry.coedges[coedge].pcurves.push(PcurveUse {
        parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
        ..PcurveUse::new(id)
    });
    ir.geometry.edges[0].carrier = EdgeCarrier::Free;
    ir
}

#[test]
fn a_nonplanar_linear_pcurve_has_a_continuous_chord_bound() {
    use cadmpeg_ir::geometry::CurveGeometry;
    use cadmpeg_ir::index::{ModelIndex, StandardIndex};

    let ir = cylinder_pcurve(
        Point2::new(std::f64::consts::FRAC_PI_2, 1.0),
        Point3::new(0.0, 1.0, 1.0),
    );
    let recovered = recover(&ir);
    let curve = recovered.document.geometry.edges[0].curve().unwrap();
    let index = ModelIndex::new_model_only(&recovered.document);
    assert!(matches!(
        index
            .curves(curve.as_str(), StandardIndex)
            .unwrap()
            .geometry,
        CurveGeometry::Solved(cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(_))
    ));
    assert!(recovered.sampled.fits.is_empty());
    let cadmpeg_ir::geometry::CurveGeometry::Solved(
        cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(nurbs),
    ) = &index
        .curves(curve.as_str(), StandardIndex)
        .unwrap()
        .geometry
    else {
        panic!("bounded spline")
    };
    for span in nurbs.knots().windows(2) {
        let angle = std::f64::consts::FRAC_PI_2 * (span[1] - span[0]);
        assert!(angle * angle / 8.0 <= recovered.sampled.residual_limit);
    }
    let midpoint = cadmpeg_ir::eval::model_curve_point_by_id(
        EvaluationAdmission::Standard,
        &index,
        curve,
        0.5,
    )
    .unwrap()
    .get();
    assert!(
        midpoint.distance(Point3::new(
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
            0.5
        )) <= recovered.sampled.residual_limit
    );
}

#[test]
fn cylinder_isoparametric_lines_recover_exact_curves() {
    for (direction, end, midpoint) in [
        (
            Point2::new(0.0, 2.0),
            Point3::new(1.0, 0.0, 2.0),
            Point3::new(1.0, 0.0, 1.0),
        ),
        (
            Point2::new(std::f64::consts::FRAC_PI_2, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(
                std::f64::consts::FRAC_1_SQRT_2,
                std::f64::consts::FRAC_1_SQRT_2,
                0.0,
            ),
        ),
        (
            Point2::new(-std::f64::consts::FRAC_PI_2, 0.0),
            Point3::new(0.0, -1.0, 0.0),
            Point3::new(
                std::f64::consts::FRAC_1_SQRT_2,
                -std::f64::consts::FRAC_1_SQRT_2,
                0.0,
            ),
        ),
    ] {
        let ir = cylinder_pcurve(direction, end);
        let recovered = recover(&ir);
        assert!(recovered.sampled.fits.is_empty());
        let edge = &recovered.document.geometry.edges[0];
        let curve = recovered
            .document
            .geometry
            .curves
            .iter()
            .find(|curve| Some(&curve.id) == edge.curve())
            .unwrap();
        let [start, finish] = edge.param_range().unwrap().get();
        let actual = decode::curve_point(
            EvaluationAdmission::Standard,
            &curve.geometry,
            f64::midpoint(start, finish),
        )
        .unwrap()
        .get();
        assert!(actual.distance(midpoint) < 1.0e-10);
    }
}

#[test]
fn planar_circles_recover_in_both_edge_directions() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::pcurve::CirclePcurve;
    use cadmpeg_ir::geometry::{SolvedCurveGeometry, SurfaceGeometry};

    for reversed in [false, true] {
        let mut ir = unit_cube().unwrap();
        let coedge = coedges_for_first_edge(&ir)[0];
        let lp = ir
            .geometry
            .loops
            .iter()
            .find(|lp| lp.id == ir.geometry.coedges[coedge].owner_loop)
            .unwrap();
        let face = ir
            .geometry
            .faces
            .iter()
            .find(|face| face.id == lp.face)
            .unwrap();
        let surface_id = face.surface.clone();
        ir.geometry
            .surfaces
            .iter_mut()
            .find(|surface| surface.id == surface_id)
            .unwrap()
            .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ));
        let (first, last) = if reversed {
            (Point3::new(0.0, 1.0, 0.0), Point3::new(1.0, 0.0, 0.0))
        } else {
            (Point3::new(1.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0))
        };
        ir.geometry.points[0].set_position(cadmpeg_ir::scalar::FinitePoint3::new(first).unwrap());
        ir.geometry.points[1].set_position(cadmpeg_ir::scalar::FinitePoint3::new(last).unwrap());
        let id = PcurveId::mint("test:recovery:pcurve#circle").unwrap();
        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry: PcurveGeometry::Circle(
                CirclePcurve::try_new(
                    Point2::new(0.0, 0.0),
                    Point2::new(1.0, 0.0),
                    Point2::new(0.0, 1.0),
                    1.0,
                )
                .unwrap(),
            ),
            metadata: PcurveMetadata::default(),
        });
        ir.geometry.coedges[coedge].pcurves.push(PcurveUse {
            parameter_range: Some(
                DirectedParameterRange::new([0.0, std::f64::consts::FRAC_PI_2]).unwrap(),
            ),
            ..PcurveUse::new(id)
        });
        ir.geometry.edges[0].carrier = EdgeCarrier::Free;
        let recovered = recover(&ir);
        assert!(recovered.sampled.fits.is_empty());
        let edge = &recovered.document.geometry.edges[0];
        let curve = recovered
            .document
            .geometry
            .curves
            .iter()
            .find(|curve| Some(&curve.id) == edge.curve())
            .unwrap();
        assert!(matches!(
            curve.geometry.solved(),
            Some(SolvedCurveGeometry::Circle(_))
        ));
        let [start, end] = edge.param_range().unwrap().get();
        for (parameter, expected) in [(start, first), (end, last)] {
            let actual =
                decode::curve_point(EvaluationAdmission::Standard, &curve.geometry, parameter)
                    .unwrap()
                    .get();
            assert!(actual.distance(expected) < 1.0e-10);
        }
    }
}

#[test]
fn certified_helix_refuses_at_the_subdivision_cap() {
    let mut ir = cylinder_pcurve(
        Point2::new(std::f64::consts::FRAC_PI_2, 1.0),
        Point3::new(0.0, 1.0, 1.0),
    );
    ir.geometry.edges[0].tolerance = cadmpeg_ir::scalar::PositiveLength::new(1.0e-15);
    let recovered = recover(&ir);
    assert_eq!(
        recovered.document.geometry.edges[0].carrier,
        EdgeCarrier::Free
    );
}

const CURVED_TOLERANCE: f64 = 1.0e-4;

fn curved_edge(
    surface: SolvedSurfaceGeometry,
    geometry: PcurveGeometry,
    range: [f64; 2],
    tolerance: f64,
) -> CadIr {
    use cadmpeg_ir::geometry::SurfaceGeometry;

    let mut ir = unit_cube().unwrap();
    let coedge = coedges_for_first_edge(&ir)[0];
    let lp = ir
        .geometry
        .loops
        .iter()
        .find(|lp| lp.id == ir.geometry.coedges[coedge].owner_loop)
        .unwrap();
    let face = ir
        .geometry
        .faces
        .iter()
        .find(|face| face.id == lp.face)
        .unwrap();
    let surface_id = face.surface.clone();
    for (point, parameter) in range.into_iter().enumerate() {
        let position = composed_point(&surface, &geometry, parameter);
        ir.geometry.points[point]
            .set_position(cadmpeg_ir::scalar::FinitePoint3::new(position).unwrap());
    }
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == surface_id)
        .unwrap()
        .geometry = SurfaceGeometry::Solved(surface);
    let id = PcurveId::mint("test:recovery:pcurve#curved").unwrap();
    ir.geometry.pcurves.push(Pcurve {
        id: id.clone(),
        geometry,
        metadata: PcurveMetadata::default(),
    });
    ir.geometry.coedges[coedge].pcurves.push(PcurveUse {
        parameter_range: Some(DirectedParameterRange::new(range).unwrap()),
        ..PcurveUse::new(id)
    });
    ir.geometry.edges[0].carrier = EdgeCarrier::Free;
    ir.geometry.edges[0].tolerance = cadmpeg_ir::scalar::PositiveLength::new(tolerance);
    ir
}

fn composed_point(
    surface: &SolvedSurfaceGeometry,
    geometry: &PcurveGeometry,
    parameter: f64,
) -> Point3 {
    let uv = decode::pcurve_uv(EvaluationAdmission::Standard, geometry, parameter)
        .unwrap()
        .get();
    decode::surface_point(EvaluationAdmission::Standard, surface, uv.u, uv.v)
        .unwrap()
        .get()
}

fn assert_certified(surface: &SolvedSurfaceGeometry, geometry: &PcurveGeometry, range: [f64; 2]) {
    let ir = curved_edge(surface.clone(), geometry.clone(), range, CURVED_TOLERANCE);
    let recovered = recover(&ir);
    assert!(recovered.sampled.fits.is_empty());
    let edge = &recovered.document.geometry.edges[0];
    let curve = recovered
        .document
        .geometry
        .curves
        .iter()
        .find(|curve| Some(&curve.id) == edge.curve())
        .expect("certified carrier");
    let [start, end] = edge.param_range().unwrap().get();
    for index in 0..=2000 {
        let fraction = f64::from(index) / 2000.0;
        let fitted = decode::curve_point(
            EvaluationAdmission::Standard,
            &curve.geometry,
            start + fraction * (end - start),
        )
        .unwrap()
        .get();
        let parameter = range[0] + fraction * (range[1] - range[0]);
        let source = composed_point(surface, geometry, parameter);
        assert!(fitted.distance(source) <= CURVED_TOLERANCE);
    }
}

fn parameter_circle() -> PcurveGeometry {
    PcurveGeometry::Circle(
        cadmpeg_ir::geometry::pcurve::CirclePcurve::try_new(
            Point2::new(0.3, 0.2),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            0.4,
        )
        .unwrap(),
    )
}

fn parameter_spline(points: [Point2; 3], weights: Option<Vec<f64>>) -> PcurveGeometry {
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points.to_vec(),
            weights,
            false,
        )
        .unwrap(),
    }
}

fn frame() -> (Point3, Vector3, Vector3) {
    (
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
}

fn sphere() -> SolvedSurfaceGeometry {
    let (center, axis, reference) = frame();
    SolvedSurfaceGeometry::Sphere(
        cadmpeg_ir::geometry::analytic::SphereSurface::try_new(center, axis, reference, 2.0)
            .unwrap(),
    )
}

#[test]
fn conic_pcurves_on_a_plane_recover_within_the_edge_tolerance() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::pcurve::{EllipsePcurve, HyperbolaPcurve, ParabolaPcurve};

    let (origin, axis, reference) = frame();
    let plane =
        SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(origin, axis, reference).unwrap());
    let center = Point2::new(0.0, 0.0);
    let x = Point2::new(1.0, 0.0);
    let y = Point2::new(0.0, 1.0);
    for (geometry, range) in [
        (
            PcurveGeometry::Ellipse(EllipsePcurve::try_new(center, x, y, 3.0, 1.0).unwrap()),
            [0.0, std::f64::consts::FRAC_PI_2],
        ),
        (
            PcurveGeometry::Parabola(ParabolaPcurve::try_new(center, x, y, 0.5).unwrap()),
            [1.0, -1.0],
        ),
        (
            PcurveGeometry::Hyperbola(HyperbolaPcurve::try_new(center, x, y, 1.0, 2.0).unwrap()),
            [0.0, 1.0],
        ),
    ] {
        assert_certified(&plane, &geometry, range);
    }
}

#[test]
fn curved_pcurves_on_a_cylinder_recover_within_the_edge_tolerance() {
    let (origin, axis, reference) = frame();
    let cylinder = SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(origin, axis, reference, 3.0)
            .unwrap(),
    );
    assert_certified(&cylinder, &parameter_circle(), [0.0, 2.0]);
    assert_certified(
        &cylinder,
        &parameter_spline(
            [
                Point2::new(0.0, 0.0),
                Point2::new(2.0, 0.1),
                Point2::new(2.5, 2.0),
            ],
            None,
        ),
        [0.0, 1.0],
    );
}

#[test]
fn curved_pcurves_on_a_cone_recover_within_the_edge_tolerance() {
    let (origin, axis, reference) = frame();
    let cone = SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            origin, axis, reference, 1.0, 0.5, 0.3,
        )
        .unwrap(),
    );
    assert_certified(
        &cone,
        &parameter_spline(
            [
                Point2::new(0.0, 0.0),
                Point2::new(0.8, 0.2),
                Point2::new(1.2, 1.0),
            ],
            Some(vec![1.0, 0.6, 1.0]),
        ),
        [0.0, 1.0],
    );
}

#[test]
fn curved_pcurves_on_a_sphere_recover_within_the_edge_tolerance() {
    assert_certified(&sphere(), &parameter_circle(), [0.0, 2.0]);
    assert_certified(&sphere(), &parameter_circle(), [2.0, 0.0]);
}

#[test]
fn curved_pcurves_on_a_nurbs_surface_recover_within_the_edge_tolerance() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};

    let net = |heights: [[f64; 3]; 3]| {
        [0.0, 1.0, 2.0]
            .into_iter()
            .zip(heights)
            .map(|(x, column)| {
                [0.0, 1.0, 2.0]
                    .into_iter()
                    .zip(column)
                    .map(|(y, z)| Point3::new(x, y, z))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    let surface = |degree: u32, knots: Vec<f64>, weights: Option<Vec<Vec<f64>>>| {
        SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(degree, knots.clone(), false),
                NurbsSurfaceAxis::new(degree, knots, false),
                NurbsSurfaceLanes::new(
                    net([[0.0, 0.2, 0.0], [0.3, 1.0, 0.1], [0.0, 0.4, 0.0]]),
                    weights,
                ),
                false,
            )
            .unwrap(),
        )
    };
    let pcurve = parameter_spline(
        [
            Point2::new(0.1, 0.1),
            Point2::new(0.9, 0.2),
            Point2::new(0.8, 0.9),
        ],
        Some(vec![1.0, 0.7, 1.0]),
    );
    let quadratic = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let weights = vec![
        vec![1.0, 0.8, 1.0],
        vec![0.8, 1.5, 0.8],
        vec![1.0, 0.8, 1.0],
    ];
    assert_certified(&surface(2, quadratic, Some(weights)), &pcurve, [0.0, 1.0]);
    assert_certified(
        &surface(1, vec![0.0, 0.0, 0.5, 1.0, 1.0], None),
        &pcurve,
        [0.0, 1.0],
    );
}

#[test]
fn isoparametric_lines_recover_exact_curves() {
    use cadmpeg_ir::geometry::analytic::{ConeSurface, TorusSurface};
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};

    let (origin, axis, reference) = frame();
    let cone = ConeSurface::try_new(origin, axis, reference, 1.0, 0.5, 0.3).unwrap();
    let torus = TorusSurface::try_new(origin, axis, reference, 3.0, 1.0).unwrap();
    let quadratic = || NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 2.0, 2.0, 2.0], false);
    let rows = [[0.0, 0.2, 0.0], [0.3, 1.0, 0.1], [0.0, 0.4, 0.0]]
        .into_iter()
        .zip([0.0, 1.0, 2.0])
        .map(|(heights, x)| {
            [0.0, 1.0, 2.0]
                .into_iter()
                .zip(heights)
                .map(|(y, z)| Point3::new(x, y, z))
                .collect()
        })
        .collect();
    let weights = vec![vec![1.0, 0.8, 1.0], vec![0.8, 1.5, 0.8], vec![1.0; 3]];
    let spline = NurbsSurface::from_lanes(
        quadratic(),
        quadratic(),
        NurbsSurfaceLanes::new(rows, Some(weights)),
        false,
    )
    .unwrap();
    for surface in [
        SolvedSurfaceGeometry::Cone(cone),
        sphere(),
        SolvedSurfaceGeometry::Torus(torus),
        SolvedSurfaceGeometry::Nurbs(spline),
    ] {
        for direction in [Point2::new(1.0, 0.0), Point2::new(0.0, 1.0)] {
            let line = PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.4, 0.3), direction).unwrap(),
            );
            for range in [[0.1, 1.2], [1.2, 0.1]] {
                let edge_only = curved_edge(surface.clone(), line.clone(), range, 1.0e-9);
                let recovered = recover(&edge_only);
                assert!(recovered.sampled.fits.is_empty());
                let edge = &recovered.document.geometry.edges[0];
                let curves = &recovered.document.geometry.curves;
                let curve = curves
                    .iter()
                    .find(|curve| Some(&curve.id) == edge.curve())
                    .expect("exact carrier");
                let [start, end] = edge.param_range().unwrap().get();
                assert!(start < end);
                for step in 0..=8 {
                    let fraction = f64::from(step) / 8.0;
                    let exact = decode::curve_point(
                        EvaluationAdmission::Standard,
                        &curve.geometry,
                        start + fraction * (end - start),
                    )
                    .unwrap()
                    .get();
                    let parameter = range[0] + fraction * (range[1] - range[0]);
                    let source = composed_point(&surface, &line, parameter);
                    assert!(
                        exact.distance(source) < 1.0e-12,
                        "{surface:?} {direction:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_curved_pcurve_refuses_at_the_subdivision_cap() {
    let ir = curved_edge(sphere(), parameter_circle(), [0.0, 2.0], 1.0e-13);
    let recovered = recover(&ir);
    assert_eq!(
        recovered.document.geometry.edges[0].carrier,
        EdgeCarrier::Free
    );
}

#[test]
fn a_line_across_a_periodic_nurbs_seam_recovers_a_sampled_fit() {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};

    let rows = [
        (1.0, 0.0),
        (1.0, 1.0),
        (-1.0, 1.0),
        (-1.0, -1.0),
        (1.0, -1.0),
        (1.0, 0.0),
    ]
    .into_iter()
    .map(|(x, y)| vec![Point3::new(x, y, 0.0), Point3::new(x, y, 1.0)])
    .collect();
    let surface = SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::new(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 0.2, 0.4, 0.6, 0.8, 1.0, 1.0], true),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsPoleGrid::Polynomial { rows },
            false,
        )
        .unwrap(),
    );
    let line = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.9, 0.0), Point2::new(0.2, 1.0)).unwrap(),
    );
    let start = composed_point(&surface, &line, 0.0);
    let end = composed_point(&surface, &line, 1.0);
    assert!(start.distance(Point3::new(1.0, -0.5, 0.0)) < 1.0e-12);
    assert!(end.distance(Point3::new(1.0, 0.5, 1.0)) < 1.0e-12);

    let ir = curved_edge(surface, line, [0.0, 1.0], CURVED_TOLERANCE);
    let recovered = recover(&ir);
    assert_eq!(recovered.sampled.fits.len(), 1);
    assert_ne!(
        recovered.document.geometry.edges[0].carrier,
        EdgeCarrier::Free
    );
}

#[test]
fn a_line_pcurve_without_a_range_recovers_the_edge_curve_on_a_spline_face() {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::SurfaceGeometry;

    let mut ir = unit_cube().unwrap();
    let old_curve = ir.geometry.edges[0].curve().unwrap().clone();
    ir.geometry.edges[0].carrier = EdgeCarrier::Free;
    ir.geometry.curves.retain(|curve| curve.id != old_curve);
    let coedge = coedges_for_first_edge(&ir)[0];
    attach_pcurve(&mut ir, coedge, false, 0.0);
    ir.geometry.coedges[coedge].pcurves[0].parameter_range = None;

    let owner = &ir.geometry.coedges[coedge].owner_loop;
    let lp = ir.geometry.loops.iter().find(|lp| lp.id == *owner).unwrap();
    let face = ir.geometry.faces.iter().find(|face| face.id == lp.face);
    let surface_id = face.unwrap().surface.clone();
    let surface = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == surface_id)
        .unwrap();
    let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.geometry.solved() else {
        panic!("cube plane")
    };
    let origin = plane.origin().get();
    let u = *plane.frame().reference().as_raw();
    let v = plane.frame().axis().as_raw().cross(u);
    // A bilinear sheet whose parameters are those of the plane.
    let rows = [-10.0, 10.0]
        .map(|s| {
            [-10.0, 10.0]
                .map(|t| {
                    Point3::new(
                        origin.x + s * u.x + t * v.x,
                        origin.y + s * u.y + t * v.y,
                        origin.z + s * u.z + t * v.z,
                    )
                })
                .to_vec()
        })
        .to_vec();
    let knots = vec![-10.0, -10.0, 10.0, 10.0];
    let sheet = NurbsSurface::new(
        NurbsSurfaceAxis::new(1, knots.clone(), false),
        NurbsSurfaceAxis::new(1, knots, false),
        NurbsPoleGrid::Polynomial { rows },
        false,
    )
    .unwrap();
    surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(sheet));

    let recovered = recover(&ir);
    assert!(recovered.document.geometry.edges[0].curve().is_some());
}

#[test]
fn a_stored_pcurve_range_that_misses_the_vertices_does_not_stop_the_edge_recovery() {
    use cadmpeg_ir::geometry::pcurve::PcurveGeneralForm;

    let mut ir = unit_cube().unwrap();
    let old_curve = ir.geometry.edges[0].curve().unwrap().clone();
    ir.geometry.edges[0].carrier = EdgeCarrier::Free;
    ir.geometry.curves.retain(|curve| curve.id != old_curve);
    let coedge = coedges_for_first_edge(&ir)[0];
    ir.geometry.coedges[coedge].sense = cadmpeg_ir::topology::Sense::Forward;
    attach_pcurve(&mut ir, coedge, false, 0.0);
    ir.geometry.coedges[coedge].pcurves[0].parameter_range = None;
    ir.geometry.pcurves.last_mut().unwrap().metadata = PcurveMetadata::General {
        form: PcurveGeneralForm::try_new(None, Some([2.0, 3.0]), None).unwrap(),
    };

    let recovered = recover(&ir);
    let document = &recovered.document.geometry;
    assert!(document.edges[0].curve().is_some());
    let range = document.coedges[coedge].pcurves[0].parameter_range.unwrap();
    let [first, last] = range.endpoints();
    assert!(first.abs() < 1.0e-9 && (last - 1.0).abs() < 1.0e-9);
}

#[test]
fn an_edge_that_keeps_its_carrier_leaves_no_recovered_curve() {
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
    use cadmpeg_ir::geometry::{CurveGeometry, ProceduralCurve};

    let mut ir = unit_cube().unwrap();
    let construction: cadmpeg_ir::ids::ProceduralCurveId =
        "test:model:construction#coarse".try_into().unwrap();
    let curve = ir.geometry.edges[0].curve().unwrap().clone();
    for carrier in &mut ir.geometry.curves {
        if carrier.id == curve {
            carrier.geometry = CurveGeometry::Procedural {
                construction: construction.clone(),
                cache: carrier.geometry.solved().cloned(),
            };
        }
    }
    let context = IntcurveSupportContext::without_discontinuities(
        [IntcurveSupportSide::new(), IntcurveSupportSide::new()],
        [0.0, 1.0],
    )
    .unwrap();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction,
        ProceduralCurveDefinition::SurfaceCurve {
            family: SurfaceCurveFamily::Parametric {
                context,
                tail: None,
            },
            fit_tolerance: Some(
                cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(0.1).unwrap(),
            ),
        },
    ));
    ir.geometry.edges[0].tolerance = Some(cadmpeg_ir::scalar::PositiveLength::new(1.0e-6).unwrap());
    let coedge = coedges_for_first_edge(&ir)[0];
    attach_pcurve(&mut ir, coedge, false, 0.0);
    let recovered = recover(&ir);
    assert!(recovered.recovered_edges.is_empty());
    assert_eq!(recovered.document.geometry.curves, ir.geometry.curves);
    assert_eq!(
        recovered.document.geometry.procedural_curves,
        ir.geometry.procedural_curves
    );
    assert_eq!(recovered.document.geometry.edges, ir.geometry.edges);
    assert_eq!(recovered.document.geometry.coedges, ir.geometry.coedges);
}

#[test]
fn a_tolerant_edge_with_an_unknown_curve_is_recovered_from_its_pcurve() {
    let mut ir = unit_cube().unwrap();
    let curve = ir.geometry.edges[0].curve().unwrap().clone();
    for carrier in &mut ir.geometry.curves {
        if carrier.id == curve {
            carrier.geometry = cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Unknown { record: None },
            );
        }
    }
    ir.geometry.edges[0].tolerance = Some(cadmpeg_ir::scalar::PositiveLength::new(1.0e-6).unwrap());
    let coedge = coedges_for_first_edge(&ir)[0];
    attach_pcurve(&mut ir, coedge, false, 0.0);
    let recovered = recover(&ir);
    let edge = &recovered.document.geometry.edges[0];
    let recovered_curve = recovered
        .document
        .geometry
        .curves
        .iter()
        .find(|curve| Some(&curve.id) == edge.curve())
        .expect("a recovered carrier");
    let replaced = recovered.document.geometry.curves.iter();
    assert!(replaced.clone().all(|carrier| carrier.id != curve));
    assert_eq!(replaced.count(), ir.geometry.curves.len());
    assert!(!matches!(
        recovered_curve.geometry,
        cadmpeg_ir::geometry::CurveGeometry::Solved(
            cadmpeg_ir::geometry::SolvedCurveGeometry::Unknown { .. }
        )
    ));
}
