// SPDX-License-Identifier: Apache-2.0
//! Bodies under a scale or a reflection across a STEP write round trip.

use std::f64::consts::{FRAC_PI_2, PI};

use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::test_support::round_trip::measures_agree;
use cadmpeg_measure::value::Quantity;
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_HEIGHT, CYLINDER_RADIUS};

use super::measured_geometry::{dish_wedge, fillet_wedge, groove_wedge, orientation_findings};
use crate::loss::StepLossCode;
use crate::test_support::exchange::{written_and_decoded, written_step};
use crate::test_support::two_cubes::append_second_cube;
use crate::test_support::{assert_valid, mirror_x_with_translation};
use crate::StepSchema;

const SCHEMAS: [StepSchema; 6] = [
    StepSchema::Ap203Edition1,
    StepSchema::Ap203Edition2,
    StepSchema::Ap214,
    StepSchema::Ap242Edition1,
    StepSchema::Ap242Edition2,
    StepSchema::Ap242Edition3,
];
const SCALE: f64 = 10.0;
const RELATIVE_TOLERANCE: f64 = 1.0e-9;

fn scaled() -> Transform {
    Transform::affine([
        [SCALE, 0.0, 0.0, 30.0],
        [0.0, SCALE, 0.0, -20.0],
        [0.0, 0.0, SCALE, 10.0],
    ])
    .expect("a finite scale")
}

fn reflected_turned_and_reduced() -> Transform {
    Transform::affine([
        [0.0, -0.5, 0.0, 3.0],
        [-0.5, 0.0, 0.0, -2.0],
        [0.0, 0.0, 0.5, 1.0],
    ])
    .expect("a finite reflection")
}

fn similarities() -> [Transform; 3] {
    [
        scaled(),
        mirror_x_with_translation(12.0, 5.0, 0.0),
        reflected_turned_and_reduced(),
    ]
}

fn under(mut ir: CadIr, transform: Transform) -> CadIr {
    for body in &mut ir.geometry.bodies {
        body.transform = Some(transform);
    }
    ir
}

fn count(report: &ExportReport, code: StepLossCode) -> usize {
    (report.losses.iter())
        .filter(|loss| loss.code == code.kind())
        .count()
}

fn assert_no_placement(text: &str, report: &ExportReport) {
    assert!(!text.contains("MAPPED_ITEM"), "{text}");
    assert!(
        !text.contains("CARTESIAN_TRANSFORMATION_OPERATOR_3D"),
        "{text}"
    );
    assert_eq!(count(report, StepLossCode::BodyNonRigidTransform), 0);
    assert_eq!(count(report, StepLossCode::PlacementOperator), 0);
}

fn assert_image_round_trips(label: &str, ir: &CadIr, schema: StepSchema) -> CadIr {
    let (text, report, decoded) = written_and_decoded(ir, schema);
    assert_no_placement(&text, &report);
    assert!(decoded
        .geometry
        .bodies
        .iter()
        .all(|body| body.transform.is_none()));
    assert_valid(&decoded);
    assert_eq!(orientation_findings(&decoded), [], "{label}");
    measures_agree(label, ir, &decoded).expect("the round trip keeps its measured geometry");
    decoded
}

fn assert_close(computed: f64, expected: f64) {
    assert!(
        (computed - expected).abs() <= RELATIVE_TOLERANCE * expected.abs().max(1.0),
        "computed {computed}, expected {expected}"
    );
}

#[test]
fn every_schema_holds_the_volume_area_and_bounds_of_a_scaled_cube() {
    let ir = under(unit_cube().expect("unit cube"), scaled());
    for schema in SCHEMAS {
        let label = format!("{schema:?}");
        let decoded = assert_image_round_trips(&label, &ir, schema);
        let (_, _, after) = measures_agree(&label, &decoded, &decoded).expect("measured");
        let [body] = after.bodies().as_slice() else {
            panic!("one body row");
        };
        let scalar = |quantity: Option<&Quantity<cadmpeg_measure::value::Scalar>>| {
            let measured = quantity.and_then(Quantity::measured).expect("measured");
            measured.value().value.get()
        };
        assert_close(scalar(body.volume().as_ref()), 1.0e6);
        assert_close(scalar(body.area().as_ref()), 6.0e4);
        let positions = || {
            (decoded.geometry.points.iter()).map(|point| {
                let position = point.position().get();
                [position.x, position.y, position.z]
            })
        };
        for (axis, low) in [30.0, -20.0, 10.0].into_iter().enumerate() {
            let along = || positions().map(|position| position[axis]);
            assert_close(along().fold(f64::INFINITY, f64::min), low);
            assert_close(along().fold(f64::NEG_INFINITY, f64::max), low + 100.0);
        }
    }
}

#[test]
fn a_similarity_of_a_cylinder_keeps_its_measured_geometry() {
    for transform in similarities() {
        let ir = under(solid_cylinder(), transform);
        let decoded = assert_image_round_trips("cylinder", &ir, StepSchema::Ap214);
        let scale = transform.linear_columns()[2].get().norm();
        let radius = decoded
            .geometry
            .surfaces
            .iter()
            .find_map(|surface| match &surface.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
                    Some(cylinder.radius().get())
                }
                _ => None,
            })
            .expect("a cylinder");
        assert_close(radius, CYLINDER_RADIUS * scale);
        let (_, _, after) = measures_agree("cylinder", &decoded, &decoded).expect("measured");
        let volume = after.bodies()[0]
            .volume()
            .as_ref()
            .and_then(Quantity::measured)
            .expect("a measured volume");
        let expected = PI * CYLINDER_RADIUS.powi(2) * CYLINDER_HEIGHT * scale.powi(3);
        assert!(
            (volume.value().value.get() - expected).abs()
                <= volume.numeric_error().get() + RELATIVE_TOLERANCE * expected
        );
    }
}

#[test]
fn a_similarity_of_toruses_and_a_sphere_keeps_their_measured_geometry() {
    let window = [0.3, 0.3 + FRAC_PI_2];
    for transform in similarities() {
        for (label, ir) in [
            ("fillet", fillet_wedge(window)),
            ("groove", groove_wedge(window)),
            ("dish", dish_wedge(window)),
        ] {
            assert_image_round_trips(label, &under(ir, transform), StepSchema::Ap242Edition3);
        }
    }
}

#[test]
fn a_carrier_shared_by_bodies_under_different_placements_is_written_once_for_each() {
    let mut ir = unit_cube().expect("unit cube");
    append_second_cube(&mut ir);
    let floor = |surface: &cadmpeg_ir::geometry::Surface| match &surface.geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => {
            plane.origin().get().z == 0.0
                && *plane.frame().axis().as_raw() == Vector3::new(0.0, 0.0, -1.0)
        }
        _ => false,
    };
    let floors: Vec<_> = (ir.geometry.surfaces.iter())
        .filter(|surface| floor(surface))
        .map(|surface| surface.id.clone())
        .collect();
    let [first, second] = floors.as_slice() else {
        panic!("one downward plane at z = 0 for each cube, not {floors:?}");
    };
    for face in &mut ir.geometry.faces {
        if face.surface == *second {
            face.surface = first.clone();
        }
    }
    ir.geometry.surfaces.retain(|surface| surface.id != *second);
    ir.geometry.bodies[1].transform = Some(scaled());

    let (text, report, decoded) = written_and_decoded(&ir, StepSchema::Ap214);
    assert_no_placement(&text, &report);
    assert_eq!(decoded.geometry.bodies.len(), 2);
    measures_agree("two cubes", &ir, &decoded).expect("each cube keeps its measured geometry");
}

#[test]
fn a_body_whose_carrier_has_no_image_keeps_its_operator_and_reports_it() {
    let mut ir = under(unit_cube().expect("unit cube"), scaled());
    ir.geometry.surfaces[0].geometry =
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });

    let (text, report) = written_step(&ir, StepSchema::Ap242Edition3);
    assert!(
        text.contains("CARTESIAN_TRANSFORMATION_OPERATOR_3D"),
        "{text}"
    );
    assert_eq!(count(&report, StepLossCode::PlacementOperator), 1);
    assert_eq!(count(&report, StepLossCode::BodyNonRigidTransform), 0);

    let (text, report) = written_step(&ir, StepSchema::Ap203Edition1);
    assert!(
        !text.contains("CARTESIAN_TRANSFORMATION_OPERATOR_3D"),
        "{text}"
    );
    assert_eq!(count(&report, StepLossCode::PlacementOperator), 0);
    assert_eq!(count(&report, StepLossCode::BodyNonRigidTransform), 1);
}

#[test]
fn a_rigidly_placed_body_keeps_its_placement() {
    let turned = Transform::affine([
        [0.0, -1.0, 0.0, 15.0],
        [1.0, 0.0, 0.0, 4.0],
        [0.0, 0.0, 1.0, 2.0],
    ])
    .expect("a rigid motion");
    let ir = under(unit_cube().expect("unit cube"), turned);
    let (text, _, decoded) = written_and_decoded(&ir, StepSchema::Ap214);
    assert!(text.contains("MAPPED_ITEM"), "{text}");
    assert_eq!(decoded.geometry.bodies[0].transform, Some(turned));
}
