// SPDX-License-Identifier: Apache-2.0
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
use crate::test_support::test_surface_fixtures::pointer_defined_surface_with_reference;
use crate::test_support::{decode, mentions};

#[test]
fn decode_rejects_unresolved_form_one_analytic_surface_references() {
    for entity_type in [190, 192, 194, 196, 198] {
        let result = decode(pointer_defined_surface_with_reference(
            entity_type,
            "",
            123,
            "00010000",
            "123,1,0,0;",
        ));
        assert!(result
            .ir()
            .geometry
            .surfaces
            .iter()
            .all(|surface| surface.id.as_str() != "iges:model:surface#D7"));
        assert!(result.report().losses.iter().any(|loss| {
            loss.message
                .contains(&format!("IGES entity type {entity_type} form 1"))
                && loss
                    .message
                    .contains("reference direction pointer is missing")
        }));
    }

    for (pointer, reference_type, status, parameters, expected) in [
        (
            "9",
            123,
            "00010000",
            "123,1,0,0;",
            "missing Directory entry D9",
        ),
        (
            "5",
            110,
            "00010000",
            "110,0,0,0,1,0,0;",
            "not type 123 form 0",
        ),
        (
            "5",
            123,
            "00010000",
            "123,1HX,0,0;",
            "components are not numeric",
        ),
        (
            "5",
            123,
            "00000000",
            "123,1,0,0;",
            "not physically dependent",
        ),
    ] {
        let result = decode(pointer_defined_surface_with_reference(
            192,
            pointer,
            reference_type,
            status,
            parameters,
        ));
        assert!(result
            .ir()
            .geometry
            .surfaces
            .iter()
            .all(|surface| surface.id.as_str() != "iges:model:surface#D7"));
        assert!(result.report().losses.iter().any(|loss| {
            loss.message.contains("IGES entity type 192 form 1") && loss.message.contains(expected)
        }));
    }

    let mut transformed_reference =
        pointer_defined_surface_with_reference(192, "5", 123, "00010000", "123,1,0,0;");
    let reference_marker = transformed_reference
        .windows(8)
        .position(|window| window == b"D      5")
        .unwrap();
    transformed_reference[reference_marker - 24..reference_marker - 16]
        .copy_from_slice(b"       9");
    let result = decode(transformed_reference);
    assert!(result
        .ir()
        .geometry
        .surfaces
        .iter()
        .all(|surface| surface.id.as_str() != "iges:model:surface#D7"));
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("IGES entity type 192 form 1")
            && loss.message.contains("prohibited transformation")
    }));
}

#[test]
fn iges_sphere_radius_remains_positive_when_the_ir_carrier_accepts_signed_radii() {
    let source = owned_test_file(&[
        OwnedTestEntity::new(116, 0, "CENTER", "00010000", "116,1,2,3,0;"),
        OwnedTestEntity::new(196, 0, "SPHERE", "00000000", "196,1,-2;"),
    ]);
    let result = decode(source);
    assert!(result.ir().geometry.surfaces.is_empty());
    assert!(mentions(
        result.report(),
        "sphere radius is not positive and finite"
    ));
}

#[test]
fn iges_torus_admits_spindle_and_horn_radii_and_refuses_non_positive_radii() {
    for (major, minor) in [("1.0", "2.0"), ("2.0", "2.0")] {
        let source = owned_test_file(&[
            OwnedTestEntity::new(116, 0, "CENTER", "00010000", "116,0,0,0,0;"),
            OwnedTestEntity::new(123, 0, "AXIS", "00010000", "123,0,0,1;"),
            OwnedTestEntity::new(123, 0, "REFDIR", "00010000", "123,1,0,0;"),
            OwnedTestEntity::new(
                198,
                1,
                "TORUS",
                "00000000",
                format!("198,1,3,{major},{minor},5;"),
            ),
        ]);
        let result = decode(source);
        assert!(
            result.report().losses.is_empty(),
            "major={major} minor={minor}: {:#?}",
            result.report().losses
        );
        assert_eq!(result.ir().geometry.surfaces.len(), 1);
    }

    for (major, minor) in [
        ("0.0", "1.0"),
        ("1.0", "0.0"),
        ("-1.0", "2.0"),
        ("2.0", "-1.0"),
    ] {
        let source = owned_test_file(&[
            OwnedTestEntity::new(116, 0, "CENTER", "00010000", "116,0,0,0,0;"),
            OwnedTestEntity::new(123, 0, "AXIS", "00010000", "123,0,0,1;"),
            OwnedTestEntity::new(123, 0, "REFDIR", "00010000", "123,1,0,0;"),
            OwnedTestEntity::new(
                198,
                1,
                "TORUS",
                "00000000",
                format!("198,1,3,{major},{minor},5;"),
            ),
        ]);
        let result = decode(source);
        assert!(result.ir().geometry.surfaces.is_empty());
        assert!(result.report().losses.iter().any(|loss| loss
            .message
            .contains("torus radii are not positive and finite")));
    }
}

#[test]
fn a_reference_direction_close_to_the_axis_gives_a_perpendicular_frame() {
    let unit = |x: f64| {
        cadmpeg_ir::scalar::UnitVector3::normalized(cadmpeg_ir::math::Vector3::new(x, 1.0, 1.0))
            .expect("a direction")
    };
    let frame = super::reference_frame(unit(1.0), Some(unit(1.0 + 1.0e-12)), "parallel", "frame")
        .expect("the directions differ");
    let [axis, reference] = [frame.axis(), frame.reference()].map(|unit| *unit.as_raw());
    assert!(axis.dot(reference).abs() < 1.0e-12);
}

#[test]
fn mirrored_type_190_plane_preserves_parameter_orientation() {
    use crate::test_support::test_owned::{
        owned_test_file_with_fields, DirectoryFields, FIXTURE_GLOBAL,
    };
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    use cadmpeg_ir::math::Point3;

    let bytes = owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(116, 0, "LOC", "00010000", "116,0,0,0,0;"),
            OwnedTestEntity::new(123, 0, "NORM", "00010000", "123,0,0,1;"),
            OwnedTestEntity::new(123, 0, "REF", "00010000", "123,1,0,0;"),
            OwnedTestEntity::new(124, 1, "REFL", "00000000", "124,1,0,0,0,0,1,0,0,0,0,-1,0;"),
            OwnedTestEntity::new(190, 1, "PLANE", "00000000", "190,1,3,5;"),
        ],
        FIXTURE_GLOBAL,
        DirectoryFields {
            transforms: &[(9, 7)],
            ..DirectoryFields::default()
        },
    );
    let result = decode(bytes);
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|s| s.id.as_str() == "iges:model:surface#D9")
        .expect("Type 190 plane should decode");
    let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.geometry.solved() else {
        panic!("expected a plane surface");
    };
    let origin = plane.origin().get();
    let u = *plane.frame().reference().as_raw();
    let v = *plane.frame().binormal().as_raw();
    let at_1_1 = Point3::new(
        origin.x + u.x + v.x,
        origin.y + u.y + v.y,
        origin.z + u.z + v.z,
    );
    assert!(
        at_1_1.distance(Point3::new(1.0, 1.0, 0.0)) < 1.0e-12,
        "S(1, 1) = {at_1_1:?}, normal = {:?}",
        plane.frame().axis().as_raw()
    );
    assert!(
        plane.frame().axis().as_raw().z > 0.5,
        "normal = {:?}",
        plane.frame().axis().as_raw()
    );
}
