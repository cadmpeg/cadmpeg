// SPDX-License-Identifier: Apache-2.0
//! STEP writer cone chart and apex tests.

#![allow(clippy::default_trait_access)]

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{curve_point_solved, surface_point_solved};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::analytic::ConeSurface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::CadIr;

use crate::loss::StepLossCode;
use crate::test_support::exchange::written_and_decoded;
use crate::test_support::has_loss;
use crate::{StepCodec, StepSchema};

use super::reports::edgeless_doc;
use crate::test_support::exchange::{decode_source, written_step};

const EPS_ZERO_ANGLE_CONE_POINT: f64 = 1.0e-9;
const ZERO_ANGLE_CONE_SAMPLES: [(f64, f64); 4] = [(0.0, 0.0), (0.3, 0.7), (-1.2, 1.1), (2.5, -0.4)];

fn zero_angle_cone_cube(radius: f64, ratio: f64) -> (CadIr, SolvedSurfaceGeometry) {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let cone = SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
            ratio,
            0.0,
        )
        .unwrap(),
    );
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(cone.clone());
    (ir, cone)
}

fn assert_no_cone_reduction(report: &ExportReport, text: &str) {
    assert!(!text.contains("CONICAL_SURFACE"), "{text}");
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.code == StepLossCode::EllipticalConeReduced.kind()),
        "{:?}",
        report.losses
    );
}

fn distance(left: Point3, right: Point3) -> f64 {
    (left.x - right.x)
        .hypot(left.y - right.y)
        .hypot(left.z - right.z)
}

#[test]
fn zero_angle_circular_cone_round_trips_as_its_cylinder() {
    let (ir, source) = zero_angle_cone_cube(2.0, 1.0);
    let (text, report, decoded) = written_and_decoded(&ir, StepSchema::Ap214);

    assert!(text.contains("CYLINDRICAL_SURFACE("), "{text}");
    assert_no_cone_reduction(&report, &text);
    let written = decoded
        .geometry
        .surfaces
        .iter()
        .find_map(|surface| match surface.geometry.solved() {
            Some(cylinder @ SolvedSurfaceGeometry::Cylinder(_)) => Some(cylinder),
            _ => None,
        })
        .expect("written cylinder surface");
    for (u, v) in ZERO_ANGLE_CONE_SAMPLES {
        let source_point = surface_point_solved(EvaluationAdmission::Standard, &source, u, v)
            .expect("source point")
            .get();
        let written_point = surface_point_solved(EvaluationAdmission::Standard, written, u, v)
            .expect("written point")
            .get();
        assert!(distance(source_point, written_point) < EPS_ZERO_ANGLE_CONE_POINT);
    }
}

#[test]
fn zero_angle_elliptical_cone_round_trips_as_an_extruded_ellipse() {
    let (ir, source) = zero_angle_cone_cube(2.0, 0.4);
    let (text, report, decoded) = written_and_decoded(&ir, StepSchema::Ap214);

    assert!(text.contains("SURFACE_OF_LINEAR_EXTRUSION("), "{text}");
    assert!(text.contains(",2.,0.8)"), "{text}");
    assert_no_cone_reduction(&report, &text);
    let sweep = decoded
        .geometry
        .procedural_surfaces
        .iter()
        .find_map(|surface| match surface.definition() {
            ProceduralSurfaceDefinition::LinearSweep(sweep) => Some(sweep),
            _ => None,
        })
        .expect("written linear extrusion");
    let section = decoded
        .geometry
        .curves
        .iter()
        .find(|curve| &curve.id == sweep.directrix())
        .and_then(|curve| curve.geometry.solved())
        .expect("extruded section curve");
    assert!(matches!(section, SolvedCurveGeometry::Ellipse(_)));
    let extrusion = sweep.direction().get();
    for (u, v) in ZERO_ANGLE_CONE_SAMPLES {
        let source_point = surface_point_solved(EvaluationAdmission::Standard, &source, u, v)
            .expect("source point")
            .get();
        let section_point = curve_point_solved(EvaluationAdmission::Standard, section, u)
            .expect("section point")
            .get();
        let written_point = Point3::new(
            section_point.x + v * extrusion.x,
            section_point.y + v * extrusion.y,
            section_point.z + v * extrusion.z,
        );
        assert!(distance(source_point, written_point) < EPS_ZERO_ANGLE_CONE_POINT);
    }
}

pub(super) fn assert_first_surface_faces_omitted(ir: &CadIr) {
    let plan = StepCodec::default()
        .plan(
            EncodeInput::new(ir, None).with_target(TargetRequest::Explicit(
                StepSchema::Ap214.descriptor().id.as_str(),
            )),
        )
        .expect("a face on a surface STEP cannot hold is left out");
    let surface = &ir.geometry.surfaces[0].id;
    let omitted = ir
        .geometry
        .faces
        .iter()
        .filter(|face| &face.surface == surface)
        .map(|face| face.id.as_str())
        .collect::<Vec<_>>();
    assert!(!omitted.is_empty());
    assert!(
        plan.report().losses.iter().any(|loss| {
            loss.code == StepLossCode::UnknownSurfaceFaceOmitted.kind()
                && omitted.iter().all(|face| loss.message.contains(face))
        }),
        "{:?}",
        plan.report().losses
    );
    assert!(
        has_loss(
            &plan.report().losses,
            StepLossCode::GeometryCarrierNotWritten.kind(),
            &[surface.as_str()]
        ),
        "{:?}",
        plan.report().losses
    );
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write the planned file");
    let decoded = decode_source(bytes).into_parts().0;
    assert_eq!(
        decoded.geometry.faces.len(),
        ir.geometry.faces.len() - omitted.len()
    );
}

#[test]
fn a_face_on_a_zero_angle_cone_of_zero_radius_is_left_out() {
    let (ir, _) = zero_angle_cone_cube(0.0, 1.0);
    assert_first_surface_faces_omitted(&ir);
}

#[test]
fn point_edge_ring_is_written_as_vertex_loop() {
    let mut ir = edgeless_doc();
    ir.geometry
        .vertices
        .retain(|vertex| vertex.id.as_str() != "test:model:vertex#v1");
    ir.geometry
        .points
        .retain(|point| point.id.as_str() != "test:model:point#p1");
    let point_curve = CurveId::mint("test:model:curve#point").expect("identity grammar");
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: point_curve.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
            cadmpeg_ir::geometry::analytic::DegenerateCurve::try_new(Point3::new(0.0, 0.0, 0.0))
                .unwrap(),
        )),
        source_object: None,
    });
    let edge = &mut ir.geometry.edges[0];
    edge.carrier = cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(point_curve));
    edge.ends.as_mut().unwrap().end = edge.ends.as_ref().unwrap().start.clone();

    let (text, report) = written_step(&ir, StepSchema::Ap214);

    assert_eq!(text.matches("VERTEX_LOOP('',").count(), 1, "{text}");
    assert!(!text.contains("EDGE_LOOP"), "{text}");
    assert!(!text.contains("POLYLINE"), "{text}");
    for code in [
        StepLossCode::EdgeNo3dCurve,
        StepLossCode::CurvelessEdgeOmitted,
        StepLossCode::GeometryCarrierNotWritten,
        StepLossCode::FaceOmittedUnclassifiedLoop,
        StepLossCode::LoopEdgeNotWritable,
    ] {
        assert!(
            !report.losses.iter().any(|loss| loss.code == code.kind()),
            "{}: {:?}",
            code.kind(),
            report.losses
        );
    }
}

#[test]
fn negative_cone_face_pcurve_is_written_in_reversed_chart() {
    let mut ir = decode_source(include_bytes!("../../../tests/fixtures/ap214_sheet.p21"))
        .into_parts()
        .0;
    let surface_id = ir.geometry.faces[0].surface.clone();
    let surface = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == surface_id)
        .expect("face surface");
    surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0,
            -0.5,
        )
        .expect("negative cone"),
    ));

    let (text, report) = written_step(&ir, StepSchema::Ap214);
    assert!(text.contains("PCURVE("));
    assert!(!text.contains("CURVE_REPLICA("));
    assert!(!text.contains("CARTESIAN_TRANSFORMATION_OPERATOR_2D("));
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::PcurveCarrierUnwritable.kind()));
}

#[test]
fn unmappable_negative_cone_pcurve_loss_names_its_face() {
    let mut ir = decode_source(include_bytes!("../../../tests/fixtures/ap214_sheet.p21"))
        .into_parts()
        .0;
    let face_id = ir.geometry.faces[0].id.clone();
    let surface_id = ir.geometry.faces[0].surface.clone();
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == surface_id)
        .expect("face surface")
        .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0,
            -0.5,
        )
        .expect("negative cone"),
    ));
    ir.geometry.pcurves[0].geometry = cadmpeg_ir::geometry::pcurve::PcurveGeometry::PolarHarmonic(
        cadmpeg_ir::geometry::pcurve::PolarHarmonicPcurve::try_new(
            cadmpeg_ir::math::Point2::new(0.0, 0.0),
            cadmpeg_ir::math::Point2::new(1.0, 0.0),
            cadmpeg_ir::math::Point2::new(0.0, 1.0),
            0.0,
            0.0,
            0.0,
        )
        .expect("polar harmonic pcurve"),
    );

    let (output, report) = written_step(&ir, StepSchema::Ap214);
    assert!(!output.contains("PCURVE("));
    assert!(report.losses.iter().any(|loss| {
        loss.code == StepLossCode::PcurveCarrierUnwritable.kind()
            && loss.message.contains(face_id.as_str())
            && loss.message.contains(ir.geometry.pcurves[0].id.as_str())
    }));
}

fn circular_cone_cube(half_angle: f64) -> CadIr {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0,
            half_angle,
        )
        .unwrap(),
    ));
    ir
}

/// A semi-angle of `pi/2` is outside `conical_surface` WR2.
#[test]
fn a_face_on_a_right_angle_cone_is_left_out() {
    assert_first_surface_faces_omitted(&circular_cone_cube(std::f64::consts::FRAC_PI_2));
}

#[test]
fn a_cone_past_a_right_angle_is_written_with_the_supplementary_semi_angle() {
    let ir = circular_cone_cube(2.0);
    let SurfaceGeometry::Solved(source) = ir.geometry.surfaces[0].geometry.clone() else {
        panic!("the fixture surface is solved")
    };
    let (text, report, decoded) = written_and_decoded(&ir, StepSchema::Ap214);

    assert!(text.contains("CONICAL_SURFACE("), "{text}");
    for code in [
        StepLossCode::UnknownSurfaceFaceOmitted,
        StepLossCode::GeometryCarrierNotWritten,
    ] {
        assert!(
            !report.losses.iter().any(|loss| loss.code == code.kind()),
            "{}: {:?}",
            code.kind(),
            report.losses
        );
    }
    assert_eq!(decoded.geometry.faces.len(), ir.geometry.faces.len());
    let written = decoded
        .geometry
        .surfaces
        .iter()
        .find_map(|surface| match surface.geometry.solved() {
            Some(cone @ SolvedSurfaceGeometry::Cone(_)) => Some(cone),
            _ => None,
        })
        .expect("written cone surface");
    let SolvedSurfaceGeometry::Cone(written_cone) = written else {
        panic!("matched a cone")
    };
    assert!(
        (written_cone.half_angle().get() - (std::f64::consts::PI - 2.0)).abs()
            < EPS_ZERO_ANGLE_CONE_POINT
    );
    for (u, v) in ZERO_ANGLE_CONE_SAMPLES {
        let source_point = surface_point_solved(EvaluationAdmission::Standard, &source, u, v)
            .expect("source point")
            .get();
        let written_point = surface_point_solved(EvaluationAdmission::Standard, written, -u, -v)
            .expect("written point")
            .get();
        assert!(distance(source_point, written_point) < EPS_ZERO_ANGLE_CONE_POINT);
    }
}

#[test]
fn a_half_turn_cone_is_written_as_its_cylinder() {
    let (text, report, decoded) =
        written_and_decoded(&circular_cone_cube(std::f64::consts::PI), StepSchema::Ap214);

    assert!(text.contains("CYLINDRICAL_SURFACE("), "{text}");
    assert_no_cone_reduction(&report, &text);
    assert_eq!(
        decoded.geometry.faces.len(),
        unit_cube().unwrap().geometry.faces.len()
    );
}

#[test]
fn a_pcurve_on_a_cone_past_a_right_angle_is_written_in_the_reversed_chart() {
    let mut ir = decode_source(include_bytes!("../../../tests/fixtures/ap214_sheet.p21"))
        .into_parts()
        .0;
    let surface_id = ir.geometry.faces[0].surface.clone();
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == surface_id)
        .expect("face surface")
        .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0,
            2.0,
        )
        .expect("cone past a right angle"),
    ));

    let (text, report, decoded) = written_and_decoded(&ir, StepSchema::Ap214);
    assert!(text.contains("CONICAL_SURFACE("), "{text}");
    assert!(text.contains("PCURVE("), "{text}");
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::PcurveCarrierUnwritable.kind()));
    assert!(!text.contains("CURVE_REPLICA("), "{text}");
    assert!(
        !text.contains("CARTESIAN_TRANSFORMATION_OPERATOR_2D("),
        "{text}"
    );
    assert_eq!(decoded.geometry.faces.len(), ir.geometry.faces.len());
}

#[track_caller]
fn assert_cone_written_as_net(surface: usize, origin_height: f64, context: &str) {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.surfaces[surface].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            Point3::new(0.0, 0.0, origin_height),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            0.4,
            0.5,
        )
        .unwrap(),
    ));

    let (text, report) = written_step(&ir, StepSchema::Ap214);
    assert!(
        text.contains("RATIONAL_B_SPLINE_SURFACE"),
        "the exact net is written"
    );
    assert!(
        !report.losses.iter().any(|loss| {
            loss.code.category() == cadmpeg_ir::report::loss::LossCategory::Geometry
                && loss.message.contains("elliptical cone surface(s)")
        }),
        "{context}"
    );
}

#[test]
fn an_unplaced_elliptical_cone_is_written_as_an_exact_net() {
    assert_cone_written_as_net(
        0,
        0.0,
        "an unplaced cone with a writable band is not reduced",
    );
}

#[test]
fn an_elliptical_cone_face_that_reaches_the_apex_is_written_as_an_exact_net() {
    use cadmpeg_ir::math::portable::Portable;
    let origin_height = 2.0 / 0.5_f64.portable_tan();
    assert_cone_written_as_net(
        2,
        origin_height,
        "a face that reaches the apex is not reduced",
    );
}

fn elliptical_cone() -> SurfaceGeometry {
    let cone = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        10.0,
        0.5,
        0.3,
    );
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone.expect("elliptical cone")))
}

/// Moves the surface `on` to a construction over an elliptical cone that no
/// face lies on.
fn construct_over_an_elliptical_cone(
    ir: &mut CadIr,
    on: usize,
    definition: impl FnOnce(cadmpeg_ir::ids::SurfaceId) -> ProceduralSurfaceDefinition,
) {
    use cadmpeg_ir::geometry::{ProceduralSurface, Surface};
    use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};

    let cone = SurfaceId::mint("test:model:surface#cone").expect("identity grammar");
    let construction =
        ProceduralSurfaceId::mint("test:model:construction#over").expect("identity grammar");
    ir.geometry.surfaces[on].geometry = SurfaceGeometry::Procedural {
        construction: construction.clone(),
        cache: None,
    };
    ir.geometry.surfaces.push(Surface {
        id: cone.clone(),
        geometry: elliptical_cone(),
        source_object: None,
    });
    let over = ProceduralSurface::new(construction, definition(cone), None);
    ir.geometry.procedural_surfaces.push(over);
}

fn part_of(support: cadmpeg_ir::ids::SurfaceId) -> ProceduralSurfaceDefinition {
    part_over([0.2, 1.4], true, support)
}

fn part_over(
    angles: [f64; 2],
    forward: bool,
    support: cadmpeg_ir::ids::SurfaceId,
) -> ProceduralSurfaceDefinition {
    use cadmpeg_ir::geometry::surface_payloads::SubsetSurfaceConstruction;
    let ranges = [angles, [-1.0, 12.0]];
    ProceduralSurfaceDefinition::Subset(
        SubsetSurfaceConstruction::try_new(support, ranges, Some(forward), Some(true), None)
            .expect("a part of the cone"),
    )
}

/// The angles between the ends of the one trim in `text`, which must run in the
/// direction that its sense states.
fn directed_trim(text: &str) -> f64 {
    let trim = text
        .lines()
        .find(|line| line.contains("RECTANGULAR_TRIMMED_SURFACE("))
        .expect("a trim");
    let fields = trim.split(',').collect::<Vec<_>>();
    let [from, to] = [fields[2], fields[3]].map(|value| value.parse::<f64>().expect("a value"));
    let forward = match fields[6] {
        ".T." => true,
        ".F." => false,
        sense => panic!("{sense} in {trim}"),
    };
    assert_eq!(to > from, forward, "{trim}");
    (to - from).abs()
}

#[test]
fn a_trim_over_an_elliptical_cone_net_runs_in_the_direction_of_its_sense() {
    let parts = [
        ([0.2, 1.4], true),
        ([0.1, 3.0], true),
        ([0.4, 0.6], true),
        ([1.0, 5.0], true),
        ([2.0, 3.0], true),
        ([5.0, 7.0], true),
        ([0.1, 6.3], true),
        ([5.0, 1.0], true),
        ([1.4, 0.2], false),
        ([1.0, 5.0], false),
    ];
    for (angles, forward) in parts {
        let mut ir = unit_cube().expect("unit cube fixture is admitted");
        construct_over_an_elliptical_cone(&mut ir, 0, |support| {
            part_over(angles, forward, support)
        });
        let (text, _) = written_step(&ir, StepSchema::Ap214);
        let stated = if forward {
            angles[1] - angles[0]
        } else {
            angles[0] - angles[1]
        };
        let stated = stated.rem_euclid(std::f64::consts::TAU);
        let written = directed_trim(&text);
        assert!(
            (written - stated).abs() < 0.2,
            "{angles:?} {forward}: {written} for {stated}"
        );
    }
}

#[test]
fn an_elliptical_cone_that_only_supports_a_face_surface_is_written_as_an_exact_net() {
    use cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction;
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::transform::Transform;

    let offset = |support| {
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            support,
            FiniteReal::new(1.0).expect("finite distance"),
        ))
    };
    let replica = |source| ProceduralSurfaceDefinition::Replica {
        source,
        transform: Transform::affine([
            [1.0, 0.0, 0.0, 3.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 4.0],
        ])
        .expect("a translation"),
    };
    let over: [(&str, fn(_) -> _); 3] = [
        ("RECTANGULAR_TRIMMED_SURFACE(", part_of),
        ("OFFSET_SURFACE(", offset),
        ("SURFACE_REPLICA(", replica),
    ];
    for (entity, definition) in over {
        let mut ir = unit_cube().expect("unit cube fixture is admitted");
        construct_over_an_elliptical_cone(&mut ir, 0, definition);
        let (text, report) = written_step(&ir, StepSchema::Ap214);
        assert!(text.contains(entity), "{entity}: {text}");
        assert!(text.contains("RATIONAL_B_SPLINE_SURFACE("), "{entity}");
        assert_no_cone_reduction(&report, &text);
    }
}

#[test]
fn a_pcurve_on_a_part_of_an_elliptical_cone_net_is_left_out() {
    let mut ir = decode_source(include_bytes!("../../../tests/fixtures/ap214_sheet.p21"))
        .into_parts()
        .0;
    let on = &ir.geometry.faces[0].surface;
    let surfaces = ir.geometry.surfaces.iter();
    let on = surfaces.map(|surface| &surface.id).position(|id| id == on);
    construct_over_an_elliptical_cone(&mut ir, on.expect("face surface"), part_of);

    let (text, report) = written_step(&ir, StepSchema::Ap214);
    assert!(directed_trim(&text) > 1.0, "{text}");
    assert!(!text.contains("PCURVE("), "{text}");
    assert!(
        has_loss(
            &report.losses,
            StepLossCode::PcurveOnEllipticalConeNet.kind(),
            &[]
        ),
        "{:?}",
        report.losses
    );
}

#[test]
fn an_elliptical_cone_net_holds_the_peak_of_a_spline_edge() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::topology::EdgeCarrier;

    const PEAK: f64 = 9.0;
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let bottom = ir.geometry.surfaces.iter_mut();
    let mut bottom = bottom.filter(|surface| surface.id.as_str().ends_with("#bottom"));
    bottom.next().expect("the bottom face").geometry = elliptical_cone();
    let edge = ir
        .geometry
        .edges
        .iter()
        .position(|edge| {
            let mut ends = edge.vertices().map(|id| {
                let vertex = ir.geometry.vertices.iter().find(|vertex| vertex.id == *id);
                let point = &vertex.expect("edge vertex").point;
                let points = &mut ir.geometry.points.iter();
                points.find(|at| at.id == *point).expect("vertex point")
            });
            ends.all(|point| {
                let at = point.position().get();
                at.y == 0.0 && at.z == 0.0
            })
        })
        .expect("the front edge of the bottom face");
    let curve = CurveId::mint("test:model:curve#peak").expect("identity grammar");
    let poles = [(0.0, 0.0), (1.25, PEAK), (2.0, 0.0), (10.0, 0.0)];
    let spline = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 0.125, 0.2, 1.0, 1.0],
        poles.map(|(x, z)| Point3::new(x, 0.0, z)).to_vec(),
        None,
        false,
    )
    .expect("a spline with a peak");
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spline)),
        parameter_range: None,
        source_object: None,
    });
    ir.geometry.edges[edge].carrier =
        EdgeCarrier::new(Some(curve), Some([0.0, 1.0])).expect("a bounded edge");

    let (_, _, decoded) = written_and_decoded(&ir, StepSchema::Ap214);
    let mut surfaces = decoded.geometry.surfaces.iter();
    let net = surfaces.find_map(|surface| match surface.geometry.solved() {
        Some(SolvedSurfaceGeometry::Nurbs(net)) => Some(net),
        _ => None,
    });
    let poles = net.expect("the net of the cone").poles();
    let heights = poles.iter().map(|pole| pole.get().z);
    let top = heights.fold(f64::MIN, f64::max);
    assert!(top >= PEAK, "the net ends at {top}");
}
