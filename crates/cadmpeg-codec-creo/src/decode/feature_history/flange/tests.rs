// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::rows::{FeatureRow, FeatureRowBody};
use crate::feature::schema::SchemaClass;
use crate::test_support::{dim_array, DimSlot};

fn scan(form: &[u8], dimensions: &[(u8, u8, &[u8])]) -> ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    let mut body = vec![0xeb, 0x04, 0xe3, 0xf6, 0x83, 0xb8, 0xe1];
    body.extend_from_slice(form);
    scan.features.rows.push(FeatureRow {
        feature_id: 7,
        root_schema_class: Some(SchemaClass::from(952)),
        stream_offset: 0,
        body: FeatureRowBody::try_from(body).expect("row header"),
        body_offset: 0,
        offset: 0,
    });
    for &(owner, kind, value) in dimensions {
        let mut row = b"\xe3\xe0\x00dtl_named_item\0\xe2\xe0\x00dtl_item\0\xe2\xe0\x0aname\0\xf1\xe1\xe0\x01type\0\xf1\x08\xe0\x01dim_type\0".to_vec();
        row.push(kind);
        row.extend_from_slice(b"\xe0\x01feat_id\0");
        row.push(owner);
        row.extend_from_slice(
            b"\xe0\x01attr_arr\0\xf8\x00\xe0\x00dim_dat_ptr\0\xe3\xe0\x02value\0",
        );
        row.extend_from_slice(value);
        row.extend_from_slice(b"\xe0\x02bck_value\0");
        row.extend_from_slice(value);
        let (bytes, _) = dim_array(b"", &[DimSlot::Prototype(&row)]);
        let decoded = crate::feature::dimensions::dimensions(&bytes);
        assert_eq!(decoded.len(), 1);
        scan.features.dimensions.extend(decoded);
    }
    scan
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
