// SPDX-License-Identifier: Apache-2.0
//! Semantic writer tests.

use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::container::sldprt_with_body;
use crate::test_support::decode_bytes;
use crate::test_support::design::assert_native;
use crate::test_support::design::operation;
use crate::test_support::history::sldprt_with_keyword_classes;
use crate::test_support::history::with_history;
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::triangle_body;

const EPS_VALUE: f64 = 1.0e-12;

fn assert_native_dimensions(ir: &cadmpeg_ir::CadIr, name: &str, expected: &[(&str, &str)]) {
    let native = sldprt_native(ir);
    let record = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|feature| feature.name == name)
        .unwrap();
    for &(key, value) in expected {
        assert_eq!(record.parameters.get(key).map(String::as_str), Some(value));
    }
}

fn assert_parameter(
    ir: &cadmpeg_ir::CadIr,
    id: &cadmpeg_ir::design::ids::ParameterId,
    expected: f64,
) {
    use cadmpeg_ir::design::parameter::ParameterValue;
    let parameter = ir
        .design
        .parameters
        .iter()
        .find(|parameter| &parameter.id == id)
        .unwrap();
    assert!(
        matches!(parameter.value, Some(ParameterValue::Number(value)) if (value.get() - expected).abs() < EPS_VALUE)
    );
}

fn assert_principal_plane(
    ir: &cadmpeg_ir::CadIr,
    name: &str,
    expected: cadmpeg_ir::design::selection::PrincipalEntity,
) {
    use cadmpeg_ir::design::{
        construction::InputReference,
        feature::FeatureOperation,
        ops::datum::DatumElement,
        selection::{PickTarget, Picks},
    };
    let FeatureOperation::Datum(datum) = operation(ir, name) else {
        panic!("{name}: datum")
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("{name}: plane")
    };
    assert!(
        matches!(plane.inputs.as_slice(), [input] if matches!(&input.reference, Some(InputReference::Picks(selection)) if matches!(&selection.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::Principal { entity, .. } if *entity == expected)))))
    );
}

#[test]
fn semantic_writer_round_trips_principal_reference_planes() {
    use cadmpeg_ir::design::{
        construction::InputReference, ops::datum::DatumElement, selection::Picks,
    };
    use cadmpeg_ir::design::{feature::FeatureOperation, selection::PrincipalEntity};
    let source = with_history(sldprt_with_body(&triangle_body()), br#"<Keywords><Feature Name="Vorne" Type="Ebene" id="2"/><Feature Name="Oben" Type="Ebene" id="3"/><Feature Name="Rechts" Type="Ebene" id="4"/><Feature Name="Plane2" Type="Plane" id="39"/><Feature Name="Reserved-shaped custom record" Type="Ebene" id="2" NativeRole="custom"/></Keywords>"#, &[
            ("moRefPlane_c", "Vorne", 2),
            ("moRefPlane_c", "Oben", 3),
            ("moRefPlane_c", "Rechts", 4),
        ]);
    let decoded = decode_bytes(source);
    let decoded = EditableDecodeResult::from(decoded);
    for (name, plane) in [
        ("Vorne", PrincipalEntity::XyPlane),
        ("Oben", PrincipalEntity::XzPlane),
        ("Rechts", PrincipalEntity::YzPlane),
    ] {
        assert_principal_plane(decoded.ir(), name, plane);
    }
    assert!(matches!(
        operation(decoded.ir(), "Plane2"),
        FeatureOperation::Datum(_)
    ));
    let FeatureOperation::Datum(custom) = operation(decoded.ir(), "Reserved-shaped custom record")
    else {
        panic!("custom datum")
    };
    assert!(
        matches!(&custom.element, DatumElement::Plane(plane) if matches!(plane.inputs.as_slice(), [input] if matches!(&input.reference, Some(InputReference::Picks(selection)) if matches!(selection.picks, Picks::Unread))))
    );
    assert_native(
        decoded.ir(),
        "Reserved-shaped custom record",
        &[("NativeRole", "custom")],
        &[],
    );

    let mut encoded = Vec::new();
    crate::test_support::plan_inherited_write(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = decode_bytes(encoded);
    for (name, plane) in [
        ("Vorne", PrincipalEntity::XyPlane),
        ("Oben", PrincipalEntity::XzPlane),
        ("Rechts", PrincipalEntity::YzPlane),
    ] {
        assert_principal_plane(regenerated.ir(), name, plane);
    }
    assert_eq!(
        sldprt_native(regenerated.ir()).feature_histories[0].features[0].kind,
        "Ebene"
    );
}

#[test]
fn semantic_writer_round_trips_sparse_localized_offset_plane() {
    use cadmpeg_ir::design::{
        construction::ScalarDimension, dimension::Dimension, feature::FeatureOperation,
        ops::datum::DatumElement,
    };
    let decoded = decode_bytes(sldprt_with_keyword_classes(br#"<Keywords><Feature Name="Plano2" Type="Plano" id="549"><Dimension Name="D1">3</Dimension></Feature></Keywords>"#, &[("moRefPlane_c", "Plano2", 549)]));
    let mut decoded = EditableDecodeResult::from(decoded);
    let FeatureOperation::Datum(datum) = operation(decoded.ir(), "Plano2") else {
        panic!("datum")
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("plane")
    };
    assert!(plane.inputs.iter().any(|input| matches!(&input.value, Some(ScalarDimension::Length(Dimension::Literal(value))) if value.get() == 3.0)), "plane: {plane:?}");
    assert_native_dimensions(decoded.ir(), "Plano2", &[("D1", "3")]);

    crate::test_support::set_dimension(
        &mut decoded.ir_mut(),
        "D1",
        -4.5,
        cadmpeg_ir::design::units::UnitSymbol::Mm,
    );
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert_eq!(native.kind, "Plano");
    assert_eq!(native.parameters["D1"], "-4.5mm");
    assert!(!native.properties.contains_key("Reference"));
    assert!(!native.properties.contains_key("Plane"));
    let FeatureOperation::Datum(datum) = operation(regenerated.ir(), "Plano2") else {
        panic!("datum")
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("plane")
    };
    assert!(
        plane.inputs.iter().any(|input| match &input.value {
            Some(ScalarDimension::Length(Dimension::Literal(value))) => value.get() == -4.5,
            Some(ScalarDimension::Length(Dimension::Parameter(id))) => {
                assert_parameter(regenerated.ir(), id, -4.5);
                true
            }
            _ => false,
        }),
        "plane: {plane:?}"
    );
}
