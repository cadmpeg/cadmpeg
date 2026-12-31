// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::curve_point;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use super::append_e5_swept_surfaces;
use crate::families::e5::records::E5Surface;
use crate::nurbs::LaneRefusals;
use crate::test_support::test_e5::{append_e5_record, e5_plane_stream};

const PLANE: u32 = 42;
const PROFILE: u32 = 5;
const FACE: u32 = 90;
const SWEPT: u32 = 6;

fn scalars(values: &[f64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn swept(stream: &[u8]) -> Vec<E5Surface> {
    let mut stream = stream.to_vec();
    append_e5_record(&mut stream, 0x00, FACE, &[]);
    swept_without_face(&stream)
}

fn swept_without_face(stream: &[u8]) -> Vec<E5Surface> {
    let mut surfaces = Vec::new();
    crate::test_support::with_service_context(|ctx| {
        append_e5_swept_surfaces(ctx, stream, &mut surfaces, &mut LaneRefusals::new())
            .expect("read the swept surfaces");
    });
    surfaces
}

fn extrusion(direction: [f64; 3], one: f64) -> Vec<u8> {
    let mut payload = vec![0x81, 0x80 + u8::try_from(PROFILE).expect("short id")];
    payload.extend_from_slice(&scalars(&direction));
    payload.extend_from_slice(&scalars(&[-1.0, 4.0, one, 0.0, 0.0, 1.0]));
    payload.extend_from_slice(&[0; 8]);
    payload
}

fn revolution(frame_v: [f64; 3], angle_scale: f64) -> Vec<u8> {
    let mut payload = vec![0x81, 0x80 + u8::try_from(PROFILE).expect("short id")];
    payload.extend_from_slice(&scalars(&[1.0, 2.0, 3.0, 1.0, 0.0, 0.0]));
    payload.extend_from_slice(&scalars(&frame_v));
    payload.extend_from_slice(&scalars(&[0.0, 0.0, 1.0]));
    payload.extend_from_slice(&scalars(&[0.0, 1.0, 0.0, 1.0]));
    payload.extend_from_slice(&[0; 8]);
    payload.extend_from_slice(&scalars(&[angle_scale, 1.0, 1.0, 0.0]));
    payload.extend_from_slice(&[0; 4]);
    payload.extend_from_slice(&scalars(&[0.0]));
    payload
}

fn plane_circle() -> Vec<u8> {
    let mut payload = vec![0x81, 0x80 + u8::try_from(PLANE).expect("short id")];
    payload.extend_from_slice(&scalars(&[3.0, 4.0]));
    payload.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
    payload.extend_from_slice(&scalars(&[2.0, 0.0, 1.0, 0.0, 0.0]));
    payload
}

/// A class-`0x82` line from `(5, 2, 3)` to `(5, 2, 7)` over `[0, 1]`.
fn model_line() -> Vec<u8> {
    let mut payload = vec![0x80];
    for word in [1_u32, 0, 0, 2, 0] {
        payload.extend_from_slice(&word.to_le_bytes());
    }
    payload.extend_from_slice(&scalars(&[0.0, 1.0]));
    for multiplicity in [2_u32, 2] {
        payload.extend_from_slice(&multiplicity.to_le_bytes());
    }
    payload.extend_from_slice(&[0, 0]);
    payload.extend_from_slice(&scalars(&[5.0, 2.0, 3.0, 5.0, 2.0, 7.0]));
    payload.extend_from_slice(&[1, 0, 1, 0]);
    payload.extend_from_slice(&scalars(&[0.0, 1.0, 1.0, 0.0]));
    payload.push(0);
    payload
}

/// A class-`0x78` curve whose jets lie on the line `(t, 2t, 3)` over `[0, 2]`.
fn model_jet() -> Vec<u8> {
    let mut payload = vec![0x80];
    for word in [5_u32, 0, 0, 2, 0] {
        payload.extend_from_slice(&word.to_le_bytes());
    }
    payload.extend_from_slice(&scalars(&[0.0, 2.0]));
    for multiplicity in [6_u32, 6] {
        payload.extend_from_slice(&multiplicity.to_le_bytes());
    }
    payload.extend_from_slice(&3_u16.to_le_bytes());
    payload.extend_from_slice(&scalars(&[0.0, 2.0, 0.0, 4.0, 3.0, 3.0]));
    payload.extend_from_slice(&scalars(&[1.0, 1.0, 2.0, 2.0, 0.0, 0.0]));
    payload.extend_from_slice(&1_u16.to_le_bytes());
    payload.extend_from_slice(&scalars(&[0.0; 6]));
    payload.extend_from_slice(&scalars(&[0.0, 2.0]));
    payload
}

fn profile_nurbs(surface: &E5Surface) -> &cadmpeg_ir::geometry::nurbs::NurbsCurve {
    let (_, geometry) = surface
        .procedure
        .as_ref()
        .and_then(|procedure| procedure.directrix.as_ref())
        .expect("profile");
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = geometry else {
        panic!("NURBS profile");
    };
    nurbs
}

fn profile_point(surface: &E5Surface, parameter: f64) -> Point3 {
    let geometry =
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(profile_nurbs(surface).clone()));
    let point = curve_point(EvaluationAdmission::Standard, &geometry, parameter)
        .expect("evaluate the profile");
    Point3::new(point.x, point.y, point.z)
}

#[test]
fn extrusion_of_a_plane_circle_scales_the_arc_length_to_the_angle() {
    let mut stream = e5_plane_stream();
    append_e5_record(&mut stream, 0x97, PROFILE, &plane_circle());
    append_e5_record(&mut stream, 0xd2, SWEPT, &extrusion([0.0, 1.0, 0.0], 1.0));
    let surfaces = swept(&stream);
    let [surface] = surfaces.as_slice() else {
        panic!("one extrusion");
    };
    assert_eq!(surface.record_id, SWEPT);
    assert_eq!(surface.neutral_uv([2.0, 3.0]), Point2::new(1.0, 3.0));
    let procedure = surface.procedure.as_ref().expect("construction");
    let ProceduralSurfaceDefinition::LinearSweep(sweep) = &procedure.definition else {
        panic!("linear sweep");
    };
    assert_eq!(sweep.direction().get(), Vector3::new(0.0, 1.0, 0.0));
    let (id, geometry) = procedure.directrix.as_ref().expect("profile");
    assert_eq!(sweep.directrix(), id);
    let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = geometry else {
        panic!("circle profile");
    };
    assert_eq!(circle.center().get(), Point3::new(5.0, 2.0, 6.0));
    assert_eq!(circle.radius().get(), 2.0);
    assert_eq!(
        *circle.frame().reference().as_raw(),
        Vector3::new(0.0, 0.0, 1.0)
    );
}

#[test]
fn revolution_states_the_angle_first_and_turns_u_toward_v() {
    for (frame_v, turn) in [([0.0, 1.0, 0.0], 1.0), ([0.0, -1.0, 0.0], -1.0)] {
        let mut stream = Vec::new();
        append_e5_record(&mut stream, 0x82, PROFILE, &model_line());
        append_e5_record(&mut stream, 0xd3, SWEPT, &revolution(frame_v, 4.0));
        let surfaces = swept(&stream);
        let [surface] = surfaces.as_slice() else {
            panic!("one revolution");
        };
        assert_eq!(surface.neutral_uv([0.5, 2.0]), Point2::new(0.5, 0.5));
        assert_eq!(surface.neutral_uv([0.25, 2.0]), Point2::new(0.5, 0.25));
        let procedure = surface.procedure.as_ref().expect("construction");
        let ProceduralSurfaceDefinition::AxisRevolution(sweep) = &procedure.definition else {
            panic!("axis revolution");
        };
        assert_eq!(sweep.axis_origin().get(), Point3::new(1.0, 2.0, 3.0));
        assert_eq!(
            *sweep.axis_direction().as_raw(),
            Vector3::new(0.0, 0.0, turn)
        );
        assert_eq!(profile_point(surface, 1.0), Point3::new(5.0, 2.0, 7.0));
    }
}

#[test]
fn a_jet_profile_keeps_its_native_parameter() {
    let mut stream = Vec::new();
    append_e5_record(&mut stream, 0x78, PROFILE, &model_jet());
    append_e5_record(&mut stream, 0xd2, SWEPT, &extrusion([0.0, 0.0, 1.0], 1.0));
    assert!(swept_without_face(&stream).is_empty());
    let surfaces = swept(&stream);
    let surface = surfaces.first().expect("one extrusion");
    assert_eq!(profile_nurbs(surface).degree(), 5);
    let point = profile_point(surface, 0.5);
    assert!(
        (point.x - 0.5).abs() < 1.0e-12
            && (point.y - 1.0).abs() < 1.0e-12
            && (point.z - 3.0).abs() < 1.0e-12
    );
}

fn parallel_curve(base: u32, word: u32, offset: f64, normal: [f64; 3], range: [f64; 2]) -> Vec<u8> {
    let mut payload = vec![0x81, 0x80 + u8::try_from(base).expect("short id")];
    payload.extend_from_slice(&scalars(&[0.0, 1.0]));
    payload.extend_from_slice(&word.to_le_bytes());
    payload.extend_from_slice(&scalars(&[offset]));
    payload.extend_from_slice(&scalars(&normal));
    payload.extend_from_slice(&scalars(&range));
    payload
}

fn offset_surface(base: u32, distance: f64, u: [f64; 2], v: [f64; 2]) -> Vec<u8> {
    let mut payload = vec![0x81, 0x80 + u8::try_from(base).expect("short id")];
    payload.extend_from_slice(&scalars(&[distance, u[0], v[0], u[1], v[1]]));
    payload
}

fn flat_nurbs_surface(record_id: u32) -> E5Surface {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    use cadmpeg_ir::geometry::SurfaceGeometry;
    let axis = NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 2.0, 2.0], false);
    let rows = vec![
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 2.0, 0.0)],
        vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 2.0, 1.0)],
    ];
    let nurbs = NurbsSurface::from_lanes(
        axis.clone(),
        axis,
        NurbsSurfaceLanes::new(rows, None),
        false,
    )
    .expect("nurbs");
    E5Surface {
        pos: 0,
        record_id,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
        uv_scale: [cadmpeg_ir::scalar::FiniteReal::ONE; 2],
        procedure: None,
        assumed_form: false,
    }
}

#[test]
fn extrusion_over_a_parallel_offset_curve_builds_an_offset_sweep() {
    let make = |offset: f64, word: u32, normal: [f64; 3]| {
        let mut stream = Vec::new();
        append_e5_record(&mut stream, 0x82, 3, &model_line());
        append_e5_record(
            &mut stream,
            0x6e,
            PROFILE,
            &parallel_curve(3, word, offset, normal, [0.0, 1.0]),
        );
        append_e5_record(&mut stream, 0xd2, SWEPT, &extrusion([0.0, 1.0, 0.0], 1.0));
        stream
    };
    let surfaces = swept(&make(-1.5, 1, [0.0, 1.0, 0.0]));
    let [surface] = surfaces.as_slice() else {
        panic!("one offset extrusion");
    };
    let procedure = surface.procedure.as_ref().expect("procedure");
    let ProceduralSurfaceDefinition::Offset(offset) = &procedure.definition else {
        panic!("offset definition");
    };
    assert_eq!(offset.distance().get(), -1.5);
    assert!(procedure
        .offset_base
        .as_ref()
        .is_some_and(|(id, _)| id.is_some()));

    let zero = swept(&make(0.0, 1, [0.0, 1.0, 0.0]));
    assert!(matches!(
        zero[0].procedure.as_ref().expect("proc").definition,
        ProceduralSurfaceDefinition::LinearSweep(_)
    ));
    assert!(swept(&make(-1.5, 2, [0.0, 1.0, 0.0])).is_empty());
    assert!(swept(&make(-1.5, 1, [1.0, 0.0, 0.0])).is_empty());
}

#[test]
fn offset_surface_reads_only_valid_nurbs_bases() {
    let mut stream = Vec::new();
    append_e5_record(
        &mut stream,
        0xd7,
        7,
        &offset_surface(10, -2.0, [0.0, 2.0], [0.0, 2.0]),
    );
    append_e5_record(
        &mut stream,
        0xd7,
        8,
        &offset_surface(10, -2.0, [2.0, 0.0], [0.0, 2.0]),
    );
    append_e5_record(
        &mut stream,
        0xd7,
        9,
        &offset_surface(99, -2.0, [0.0, 2.0], [0.0, 2.0]),
    );
    append_e5_record(&mut stream, 0x00, FACE, &[]);
    let mut surfaces = vec![flat_nurbs_surface(10)];
    super::append_e5_offset_surfaces(&stream, &mut surfaces).expect("offset surfaces");
    assert_eq!(surfaces.len(), 2);
    assert_eq!(surfaces[1].record_id, 7);
    let procedure = surfaces[1].procedure.as_ref().expect("procedure");
    let ProceduralSurfaceDefinition::Offset(offset) = &procedure.definition else {
        panic!("offset");
    };
    assert_eq!(offset.support().as_str(), "catia:e5:surf#0");
    assert_eq!(offset.distance().get(), -2.0);
    assert!(procedure
        .offset_base
        .as_ref()
        .is_some_and(|(id, _)| id.is_none()));
}

#[test]
fn extrusion_fits_a_pcurve_profile_on_a_nurbs_surface_and_chains_sweeps() {
    let mut line_on_nurbs = vec![0x81, 0x80 + 13];
    line_on_nurbs.extend_from_slice(&scalars(&[0.0, 0.0, 1.0, 1.0, 0.0, 2.0]));
    let mut stream = Vec::new();
    append_e5_record(&mut stream, 0xe7, 10, &[]);
    append_e5_record(&mut stream, 0xd4, 13, &[0x81, 0x80 + 10]);
    append_e5_record(&mut stream, 0x96, PROFILE, &line_on_nurbs);
    append_e5_record(&mut stream, 0xd2, 11, &extrusion([0.0, 0.0, 1.0], 1.0));
    let mut line_on_sweep = vec![0x81, 0x80 + 11];
    line_on_sweep.extend_from_slice(&scalars(&[0.0, 0.0, 1.0, 0.5, 0.0, 2.0]));
    append_e5_record(&mut stream, 0x96, 12, &line_on_sweep);
    let mut owner = vec![0x81, 0x80 + 12];
    owner.extend_from_slice(&scalars(&[1.0, 0.0, 0.0, -1.0, 4.0, 1.0, 0.0, 0.0, 1.0]));
    owner.extend_from_slice(&[0; 8]);
    append_e5_record(&mut stream, 0xd2, SWEPT, &owner);
    append_e5_record(&mut stream, 0x00, FACE, &[]);

    let mut surfaces = vec![flat_nurbs_surface(10)];
    let mut refusal = LaneRefusals::new();
    crate::test_support::with_service_context(|ctx| {
        append_e5_swept_surfaces(ctx, &stream, &mut surfaces, &mut refusal)
            .expect("swept surfaces");
    });
    let fitted = crate::loss::CatiaLossCode::GeometryDirectrixCurveFitted
        .note("")
        .code;
    let notes = refusal.take_notes();
    assert_eq!(notes.iter().filter(|note| note.code == fitted).count(), 2);
    assert_eq!(surfaces.len(), 3);
    assert_eq!(surfaces[1].record_id, 11);
    assert_eq!(surfaces[2].record_id, SWEPT);
    let mid = profile_point(&surfaces[1], 1.0);
    assert!(mid.distance(Point3::new(1.0, 1.0, 0.25)) < 1.0e-4);
    let chained = profile_point(&surfaces[2], 1.0);
    assert!(chained.distance(Point3::new(1.0, 1.0, 0.75)) < 1.0e-4);
}

#[test]
fn reversed_dependency_chain_resolves_without_retrying_settled_failures() {
    let mut stream = Vec::new();
    append_e5_record(&mut stream, 0xe7, 10, &[]);
    let mut line_on_sweep = vec![0x81, 0x80 + 11];
    line_on_sweep.extend_from_slice(&scalars(&[0.0, 0.0, 1.0, 0.5, 0.0, 2.0]));
    append_e5_record(&mut stream, 0x96, 13, &line_on_sweep);
    let mut owner = vec![0x81, 0x80 + 13];
    owner.extend_from_slice(&scalars(&[1.0, 0.0, 0.0, -1.0, 4.0, 1.0, 0.0, 0.0, 1.0]));
    owner.extend_from_slice(&[0; 8]);
    append_e5_record(&mut stream, 0xd2, 12, &owner);
    let mut bad_line = vec![0x81, 0x80 + 10];
    bad_line.extend_from_slice(&scalars(&[0.0, 0.0, 1.0, 1.0, 2.0, 0.0]));
    append_e5_record(&mut stream, 0x96, 15, &bad_line);
    let mut bad_owner = vec![0x81, 0x80 + 15];
    bad_owner.extend_from_slice(&scalars(&[1.0, 0.0, 0.0, -1.0, 4.0, 1.0, 0.0, 0.0, 1.0]));
    bad_owner.extend_from_slice(&[0; 8]);
    append_e5_record(&mut stream, 0xd2, 14, &bad_owner);
    let mut line_on_nurbs = vec![0x81, 0x80 + 10];
    line_on_nurbs.extend_from_slice(&scalars(&[0.0, 0.0, 1.0, 1.0, 0.0, 2.0]));
    append_e5_record(&mut stream, 0x96, PROFILE, &line_on_nurbs);
    append_e5_record(&mut stream, 0xd2, 11, &extrusion([0.0, 0.0, 1.0], 1.0));
    append_e5_record(&mut stream, 0x00, FACE, &[]);

    let mut surfaces = vec![flat_nurbs_surface(10)];
    crate::test_support::with_service_context(|ctx| {
        append_e5_swept_surfaces(ctx, &stream, &mut surfaces, &mut LaneRefusals::new())
            .expect("swept surfaces");
    });
    assert_eq!(surfaces.len(), 3);
    assert_eq!(surfaces[1].record_id, 11);
    assert_eq!(surfaces[2].record_id, 12);
}

#[test]
fn e5_swept_surfaces_decodes_class_66_ellipse_profile_and_refuses_malformed() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let ellipse_payload =
        |u_axis: [f64; 3], v_axis: [f64; 3], r_u: f64, r_v: f64, lo: f64, hi: f64, unit: f64| {
            let mut payload = vec![0x80];
            payload.extend_from_slice(&scalars(&[
                1.0, 2.0, 3.0, u_axis[0], u_axis[1], u_axis[2], v_axis[0], v_axis[1], v_axis[2],
                r_u, r_v, lo, hi, unit, 0.0,
            ]));
            payload
        };

    let mut stream = Vec::new();
    append_e5_record(
        &mut stream,
        0x66,
        PROFILE,
        &ellipse_payload(
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            3.0,
            5.0,
            0.0,
            std::f64::consts::TAU,
            1.0,
        ),
    );
    append_e5_record(&mut stream, 0xd2, SWEPT, &extrusion([0.0, 0.0, 1.0], 1.0));
    append_e5_record(&mut stream, 0x00, FACE, &[]);

    let (native_count, standard_swept) = crate::test_support::with_service_context(|ctx| {
        let mut native = Vec::new();
        append_e5_swept_surfaces(ctx, &stream, &mut native, &mut LaneRefusals::new())
            .expect("native E5 sweeps");
        let standard = super::e5_swept_surfaces(ctx, &stream, &mut LaneRefusals::new())
            .expect("standard E5 sweeps");
        (native.len(), standard)
    });
    assert_eq!(native_count, 0, "native E5 route does not admit class 0x66");
    assert_eq!(standard_swept.len(), 1);
    assert_eq!(standard_swept[0].record_id, SWEPT);
    let procedure = standard_swept[0]
        .procedure
        .as_ref()
        .expect("swept procedure");
    let (_, CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse))) =
        procedure.directrix.as_ref().expect("ellipse directrix")
    else {
        panic!("expected solved ellipse directrix");
    };
    assert_eq!(ellipse.center().get(), Point3::new(1.0, 2.0, 3.0));
    assert!((ellipse.major_radius().get() - 5.0).abs() < 1e-12);
    assert!((ellipse.minor_radius().get() - 3.0).abs() < 1e-12);
    // The second semiaxis is the larger one, and the carrier still turns from
    // the first stored axis to the second.
    assert_eq!(
        *ellipse.frame().axis().as_raw(),
        Vector3::new(0.0, 0.0, 1.0)
    );

    for bad_payload in [
        // Non-orthogonal axes
        ellipse_payload(
            [1.0, 0.0, 0.0],
            [0.5, 0.866_025_4, 0.0],
            3.0,
            5.0,
            0.0,
            6.0,
            1.0,
        ),
        // Non-increasing limits
        ellipse_payload([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 3.0, 5.0, 6.0, 6.0, 1.0),
        // Non-unit scale sentinel
        ellipse_payload([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 3.0, 5.0, 0.0, 6.0, 2.0),
        // Truncated payload
        vec![0x80; 16],
    ] {
        let mut bad_stream = Vec::new();
        append_e5_record(&mut bad_stream, 0x66, PROFILE, &bad_payload);
        append_e5_record(
            &mut bad_stream,
            0xd2,
            SWEPT,
            &extrusion([0.0, 0.0, 1.0], 1.0),
        );
        append_e5_record(&mut bad_stream, 0x00, FACE, &[]);
        let found = crate::test_support::with_service_context(|ctx| {
            super::e5_swept_surfaces(ctx, &bad_stream, &mut LaneRefusals::new())
                .expect("malformed ellipse refusal")
        });
        assert!(
            found.is_empty(),
            "malformed class 0x66 ellipse must be refused"
        );
    }
}
