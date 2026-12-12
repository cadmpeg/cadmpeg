// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::rows::{FeatureRow, FeatureRowBody};
use crate::test_support::{dim_array, DimSlot};

fn scan(form: &[u8], dimensions: &[(u8, u8, &[u8])]) -> ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    let mut body = vec![0xeb, 0x04, 0xe3, 0xf6, 0x83, 0xae, 0xe1];
    body.extend_from_slice(form);
    scan.features.rows.push(FeatureRow {
        feature_id: 7,
        root_schema_class: Some(SchemaClass::Surface),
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
fn flat_wall_uses_its_unique_signed_dimension_and_reports_unread_side() {
    let scan = scan(
        &[0x84, 0],
        &[
            (7, 9, &[0x48, 0, 0]),
            (7, 9, &[0x48, 0, 0]),
            (8, 9, &[0x2f, 0x10, 0]),
            (7, 1, &[0x2f, 0x10, 0]),
        ],
    );
    let operation = wall_operation(&scan, &SourceUnitCarriers::default(), 7).expect("flat wall");
    assert!(
        matches!(&operation, Operation::Wall { thickness: Some(value), .. } if value.get() == -2.0)
    );
    assert_eq!(
        crate::loss::CreoLossCode::FeatureWallOperandsUnresolved
            .note("unread wall side")
            .code
            .to_string(),
        "creo/feature.wall-operands-unresolved"
    );
    let scaled = Operation::read(operation, cadmpeg_ir::scalar::PositiveReal::new(25.4))
        .expect("scaled wall");
    assert!(
        matches!(scaled, Operation::Wall { thickness: Some(value), .. } if (value.get() + 50.8).abs() < 1.0e-12)
    );
}

#[test]
fn flat_wall_keeps_missing_conflicting_zero_and_unread_thickness_unread() {
    for dimensions in [
        vec![],
        vec![(7, 9, &[0x48, 0, 0][..]), (7, 9, &[0x2f, 0x10, 0][..])],
        vec![(7, 9, &[0x18][..])],
        vec![(7, 9, &[0x0e][..])],
    ] {
        let scan = scan(&[0x84, 0], &dimensions);
        assert!(matches!(
            wall_operation(&scan, &SourceUnitCarriers::default(), 7),
            Some(Operation::Wall {
                thickness: None,
                ..
            })
        ));
    }
}

#[test]
fn flat_wall_rejects_missing_other_and_conflicting_forms() {
    for form in [vec![], vec![1], vec![0x84]] {
        assert!(wall_operation(&scan(&form, &[]), &SourceUnitCarriers::default(), 7).is_none());
    }
    let mut scan = scan(&[0x84, 0], &[]);
    let mut rival = scan.features.rows[0].clone();
    rival.root_schema_class = Some(SchemaClass::Protrusion);
    scan.features.rows.push(rival);
    assert!(wall_operation(&scan, &SourceUnitCarriers::default(), 7).is_none());
    scan.features.rows.clear();
    assert!(wall_operation(&scan, &SourceUnitCarriers::default(), 7).is_none());
}
