use std::collections::BTreeSet;

use cadmpeg_ir::design::parameter::{Deviations, Tolerance as DimensionTolerance};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::pmi::modifiers::ToleranceModifier;
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition, PmiDimensionKind as DimensionKind, PmiTarget};
use cadmpeg_ir::CadIr;

use super::{annotation_named, datum_names, named_tolerance, MM_PER_INCH, VALUE_TOLERANCE};
use crate::test_support::nist::ftc_06;

fn cylinder_geometry(
    ir: &cadmpeg_ir::CadIr,
    annotation: &cadmpeg_ir::pmi::PmiAnnotation,
) -> Vec<(f64, [f64; 3], [f64; 3])> {
    annotation
        .targets
        .iter()
        .map(|target| {
            let PmiTarget::Face { face } = &target.entity else {
                panic!(
                    "{} target is a face",
                    annotation.name.as_deref().unwrap_or("PMI")
                );
            };
            let face = ir
                .geometry
                .faces
                .iter()
                .find(|candidate| &candidate.id == face)
                .expect("target face");
            let surface = ir
                .geometry
                .surfaces
                .iter()
                .find(|candidate| candidate.id == face.surface)
                .expect("target surface");
            let Some(SolvedSurfaceGeometry::Cylinder(cylinder)) = surface.geometry.solved() else {
                panic!(
                    "{} target is a cylinder",
                    annotation.name.as_deref().unwrap_or("PMI")
                );
            };
            let origin = cylinder.origin().get();
            let axis = cylinder.frame().axis().as_raw();
            (
                cylinder.radius().get(),
                [origin.x, origin.y, origin.z],
                [axis.x, axis.y, axis.z],
            )
        })
        .collect()
}

fn axis_parallel(actual: [f64; 3], expected: [f64; 3]) -> bool {
    let dot = actual
        .into_iter()
        .zip(expected)
        .map(|(actual, expected)| actual * expected)
        .sum::<f64>();
    (dot.abs() - 1.0).abs() < VALUE_TOLERANCE
}

fn assert_radius_count(geometries: &[(f64, [f64; 3], [f64; 3])], radius: f64, count: usize) {
    assert_eq!(
        geometries
            .iter()
            .filter(|(actual, _, _)| (actual - radius).abs() < VALUE_TOLERANCE)
            .count(),
        count,
        "radius {radius} mm"
    );
}

/// Asserts that `annotation` is a dimension of `kind` with the nominal
/// `nominal_mm` and the deviations `deviation_mm` below and above it.
#[track_caller]
fn assert_symmetric_dimension(
    annotation: &PmiAnnotation,
    kind: &DimensionKind,
    nominal_mm: f64,
    deviation_mm: f64,
) {
    let PmiDefinition::Dimension(dimension) = &annotation.definition else {
        panic!("{:?} dimension", annotation.name)
    };
    assert_eq!(dimension.dimension, *kind);
    let nominal = dimension.literal_nominal().expect("dimension nominal");
    assert!((nominal.value.get() - nominal_mm).abs() < VALUE_TOLERANCE);
    let Some(DimensionTolerance::Deviations(Deviations { lower, upper })) =
        dimension.tolerance.as_ref()
    else {
        panic!("{:?} plus-minus tolerance", annotation.name)
    };
    assert!((lower.get() + deviation_mm).abs() < VALUE_TOLERANCE);
    assert!((upper.get() - deviation_mm).abs() < VALUE_TOLERANCE);
}

/// Whether a target of `annotation` is a face on the sphere of `radius` at
/// `center`.
fn targets_sphere(ir: &CadIr, annotation: &PmiAnnotation, radius: f64, center: [f64; 3]) -> bool {
    annotation.targets.iter().any(|target| {
        let PmiTarget::Face { face: face_id } = &target.entity else {
            return false;
        };
        let Some(face) = ir.geometry.faces.iter().find(|face| &face.id == face_id) else {
            return false;
        };
        let Some(surface) = ir
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface)
        else {
            return false;
        };
        let Some(SolvedSurfaceGeometry::Sphere(sphere)) = surface.geometry.solved() else {
            return false;
        };
        let actual = sphere.center().get();
        (sphere.radius().get() - radius).abs() < VALUE_TOLERANCE
            && (actual.x - center[0]).abs() < VALUE_TOLERANCE
            && (actual.y - center[1]).abs() < VALUE_TOLERANCE
            && (actual.z - center[2]).abs() < VALUE_TOLERANCE
    })
}

#[test]
fn ftc_06_emits_base_datums_with_face_targets() {
    let result = ftc_06();
    let ir = result.ir();
    let expected = [
        ("G", 1, "cylinder"),
        ("H", 1, "cylinder"),
        ("J", 2, "plane"),
        ("K", 2, "plane"),
    ];

    for (identification, target_count, surface_kind) in expected {
        let annotations = ir
            .model
            .pmi
            .iter()
            .filter(|annotation| {
                matches!(
                    &annotation.definition,
                    PmiDefinition::Datum { identification: Some(actual) }
                        if actual == identification
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            annotations.len(),
            1,
            "expected one datum {identification} annotation"
        );
        let annotation = annotations.first().expect("datum annotation");
        let faces = annotation
            .targets
            .iter()
            .filter_map(|target| match &target.entity {
                PmiTarget::Face { face } => Some(face),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(annotation.targets.len(), target_count);
        assert_eq!(faces.len(), target_count, "datum {identification} faces");

        for face_id in faces {
            let face = ir
                .geometry
                .faces
                .iter()
                .find(|face| &face.id == face_id)
                .expect("datum target face");
            let surface = ir
                .geometry
                .surfaces
                .iter()
                .find(|surface| surface.id == face.surface)
                .expect("datum target surface");
            let actual_kind = match surface.geometry.solved() {
                Some(SolvedSurfaceGeometry::Cylinder(_)) => "cylinder",
                Some(SolvedSurfaceGeometry::Plane(_)) => "plane",
                _ => "other",
            };
            assert_eq!(
                actual_kind, surface_kind,
                "datum {identification} target surface"
            );
        }
    }
}

#[test]
fn ftc_06_positions_target_typed_cylinders_only() {
    let result = ftc_06();
    let ir = result.ir();
    let position = named_tolerance(
        ir,
        "Position12",
        0.025,
        &["A", "B", "C"],
        &[ToleranceModifier::MaximumMaterialRequirement],
    );
    assert_eq!(position.targets.len(), 8);
    let geometry = cylinder_geometry(ir, position);
    assert_radius_count(&geometry, 7.9375, 4);
    assert_radius_count(&geometry, 5.2705, 4);
    for radius in [7.9375, 5.2705] {
        let expected = [
            (-133.35, -57.15),
            (-133.35, -184.15),
            (133.35, -57.15),
            (133.35, -184.15),
        ];
        let actual = geometry
            .iter()
            .filter(|(actual_radius, _, _)| (actual_radius - radius).abs() < VALUE_TOLERANCE)
            .collect::<Vec<_>>();
        for (x, z) in expected {
            assert!(
                actual.iter().any(|(_, origin, axis)| {
                    (origin[0] - x).abs() < VALUE_TOLERANCE
                        && (origin[2] - z).abs() < VALUE_TOLERANCE
                        && axis_parallel(*axis, [0.0, 1.0, 0.0])
                }),
                "missing {radius} mm cylinder axis at X={x} mm, Z={z} mm"
            );
        }
    }

    for (name, x, expected_datums) in [
        ("Position15", -76.2, ["D", "H"]),
        ("Position16", 76.2, ["D", "G"]),
    ] {
        let annotation = annotation_named(ir, name);
        let PmiDefinition::GeometricTolerance {
            tolerance,
            magnitude: Some(magnitude),
            datum_system,
            ..
        } = &annotation.definition
        else {
            panic!("{name} geometric tolerance")
        };
        assert_eq!(
            tolerance,
            &cadmpeg_ir::pmi::GeometricToleranceKind::Position
        );
        assert!((magnitude.get().value.get() - 0.015 * MM_PER_INCH).abs() < VALUE_TOLERANCE);
        let datums = datum_system
            .as_ref()
            .map(|system| datum_names(ir, system))
            .unwrap_or_default();
        assert_eq!(
            datums,
            expected_datums
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>(),
            "{name} ordered datum references"
        );
        assert_eq!(annotation.targets.len(), 1);
        let geometry = cylinder_geometry(ir, annotation);
        let [(radius, origin, axis)] = geometry.as_slice() else {
            panic!("{name} has one cylinder target")
        };
        assert!((origin[0] - x).abs() < VALUE_TOLERANCE);
        assert!((origin[2] + 158.75).abs() < VALUE_TOLERANCE);
        assert!((radius - 3.175).abs() < VALUE_TOLERANCE);
        assert!(
            axis_parallel(*axis, [0.0, 1.0, 0.0]),
            "{name} cylinder axis direction"
        );
    }
}

#[test]
fn ftc_06_diameter8_targets_both_counted_spheres() {
    let result = ftc_06();
    let spherical_target_losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code
                .local_code()
                .starts_with("pmi.swift-spherical-diameter-")
        })
        .map(|loss| (loss.code.local_code().to_owned(), loss.message.clone()))
        .collect::<Vec<_>>();
    assert!(
        spherical_target_losses
            .iter()
            .any(|(code, _)| code == "pmi.swift-spherical-diameter-count-text-equal-radius-assumed"),
        "expected the count-text inference loss; got {spherical_target_losses:?}"
    );
    assert!(
        spherical_target_losses
            .iter()
            .all(|(code, _)| code != "pmi.swift-spherical-diameter-target-unresolved"),
        "unexpected unresolved sphere target loss: {spherical_target_losses:?}"
    );
    let ir = result.ir();
    let annotation = annotation_named(ir, "Diameter8");
    assert_symmetric_dimension(
        annotation,
        &DimensionKind::SphericalDiameter,
        1.250 * MM_PER_INCH,
        0.008 * MM_PER_INCH,
    );

    for x in [-114.3, 114.3] {
        assert!(
            targets_sphere(ir, annotation, 15.875, [x, 63.5, -107.95]),
            "Diameter8 must target the sphere centered at ({x}, 63.5, -107.95)"
        );
    }
}

#[test]
fn ftc_06_diameter7_maps_to_its_spherical_radius_owner() {
    let result = ftc_06();
    let ir = result.ir();
    let annotation = annotation_named(ir, "Diameter7");
    assert_symmetric_dimension(
        annotation,
        &DimensionKind::SphericalRadius,
        0.5 * MM_PER_INCH,
        0.508,
    );

    assert!(
        targets_sphere(ir, annotation, 12.7, [0.0, 97.79, -15.875]),
        "Diameter7 must retain the supported spherical-radius target"
    );
}

#[test]
fn ftc_06_row_89_display_depicts_the_individually_applied_position() {
    let result = ftc_06();
    let individually = super::depicted_names(result.ir())
        .into_iter()
        .filter(|(text, _)| text.as_deref() == Some("4X INDIVIDUALLY"))
        .collect::<Vec<_>>();
    assert_eq!(
        individually,
        [(
            Some("4X INDIVIDUALLY".to_owned()),
            vec!["Position14".to_owned()]
        )]
    );
}
