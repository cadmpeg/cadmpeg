// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::schema::SchemaClass;

fn scan(form: &[u8], dimensions: &[(u8, u8, &[u8])]) -> ContainerScan<'static> {
    crate::test_support::dimensioned_feature_scan(0xb8, SchemaClass::from(952), form, dimensions)
}

#[test]
fn flange_angle_assumed_uses_owner_type_and_consensus() {
    let scan = scan(
        &[0],
        &[
            (7, 10, &[0x48, 0, 0]),
            (7, 10, &[0x48, 0, 0]),
            (8, 10, &[0x48, 0, 0]),
            (7, 1, &[0x48, 0, 0]),
        ],
    );
    let operation = flange_operation(&scan, 7).expect("flange");
    assert!(
        matches!(operation, Operation::Flange { angle: Some(value) } if (value.get() - (-2.0_f64).to_radians()).abs() < 1.0e-12)
    );
    assert_eq!(
        crate::loss::CreoLossCode::FeatureFlangeAngleAssumed
            .note("type-10 sweep assumption")
            .code
            .to_string(),
        "creo/feature.flange-angle-assumed"
    );
    assert_eq!(
        crate::loss::CreoLossCode::FeatureFlangeOperandsUnresolved
            .note("unread attachment and dimensional roles")
            .code
            .to_string(),
        "creo/feature.flange-operands-unresolved"
    );
}

#[test]
fn flange_keeps_missing_conflicting_and_unread_angles_unread() {
    for dimensions in [
        vec![],
        vec![(7, 10, &[0x48, 0, 0][..]), (7, 10, &[0x2f, 0x10, 0][..])],
        vec![(7, 10, &[0x0e][..])],
    ] {
        assert!(matches!(
            flange_operation(&scan(&[0], &dimensions), 7),
            Some(Operation::Flange { angle: None })
        ));
    }
}

#[test]
fn flange_rejects_missing_other_and_conflicting_forms() {
    for form in [vec![], vec![1], vec![0x84]] {
        assert!(flange_operation(&scan(&form, &[]), 7).is_none());
    }
    let mut scan = scan(&[0], &[]);
    let mut rival = scan.features.rows.first().expect("row").clone();
    rival.root_schema_class = Some(SchemaClass::Surface);
    scan.features.rows.push(rival);
    assert!(flange_operation(&scan, 7).is_none());
    scan.features.rows.clear();
    assert!(flange_operation(&scan, 7).is_none());
}
