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

/// A unit cube whose first surface is a semi-angle 0 cone over a section of
/// `radius` and `ratio`.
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

/// Plans `ir`, whose first surface has no STEP surface record, and reads the
/// written file back: the faces on that surface are left out, the loss names
/// them, and the other faces are written.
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

/// A semi-angle 0 cone of radius 0 is a line, which no STEP surface states.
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
    // The half-turn of the chart is applied to the pcurve itself.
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

/// A unit cube whose first surface is a circular cone of `half_angle`.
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

/// Plans a document whose first surface is a circular cone of `half_angle`.
fn circular_cone_plan(
    half_angle: f64,
) -> Result<cadmpeg_ir::codec::write::ExportPlan, cadmpeg_ir::codec::write::EncodeError> {
    crate::StepCodec::default().plan(
        EncodeInput::new(&circular_cone_cube(half_angle), None).with_target(
            TargetRequest::Explicit(crate::StepSchema::Ap214.descriptor().id.as_str()),
        ),
    )
}

#[test]
fn cone_semi_angle_inside_wr2_is_planned() {
    assert!(circular_cone_plan(0.5).is_ok());
}

#[test]
fn zero_cone_semi_angle_is_planned_as_a_cylinder() {
    assert!(circular_cone_plan(0.0).is_ok());
}

#[test]
fn negative_cone_semi_angle_inside_wr2_is_planned() {
    assert!(circular_cone_plan(-0.715_584_993_317_674_8).is_ok());
}

/// A semi-angle of `pi/2` is outside `conical_surface` WR2.
#[test]
fn a_face_on_a_right_angle_cone_is_left_out() {
    assert_first_surface_faces_omitted(&circular_cone_cube(std::f64::consts::FRAC_PI_2));
}

#[test]
fn a_face_on_a_negative_right_angle_cone_is_left_out() {
    assert_first_surface_faces_omitted(&circular_cone_cube(-std::f64::consts::FRAC_PI_2));
}

/// `radius + v tan(angle)` repeats with period `pi`: a semi-angle of 2 rad
/// is the semi-angle `pi - 2` over the reversed axis, at `(-u, -v)`.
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

/// A semi-angle of `pi` is the semi-angle 0 cone, a cylinder over the origin
/// section.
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
    // The chart's half-turn is applied to the pcurve itself.
    assert!(!text.contains("CURVE_REPLICA("), "{text}");
    assert!(
        !text.contains("CARTESIAN_TRANSFORMATION_OPERATOR_2D("),
        "{text}"
    );
    assert_eq!(decoded.geometry.faces.len(), ir.geometry.faces.len());
}

/// Fail unless a unit cube whose surface `surface` is an elliptical cone with
/// its origin at the height `origin_height` writes that cone as an exact net.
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

/// An unplaced elliptical cone over a writable band is written as its exact
/// rational net, not reduced to a circular cone.
#[test]
fn an_unplaced_elliptical_cone_is_written_as_an_exact_net() {
    assert_cone_written_as_net(
        0,
        0.0,
        "an unplaced cone with a writable band is not reduced",
    );
}

/// A face that reaches the apex of an unplaced elliptical cone still writes
/// the exact net, with its band end at the apex.
#[test]
fn an_elliptical_cone_face_that_reaches_the_apex_is_written_as_an_exact_net() {
    use cadmpeg_ir::math::portable::Portable;
    // The front face spans the heights 0 and 10 over the axis; the cone's
    // apex sits at the height of its lower vertices.
    let origin_height = 2.0 / 0.5_f64.portable_tan();
    assert_cone_written_as_net(
        2,
        origin_height,
        "a face that reaches the apex is not reduced",
    );
}
