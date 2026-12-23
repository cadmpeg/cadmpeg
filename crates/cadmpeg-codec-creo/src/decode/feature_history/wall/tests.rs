// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::schema::SchemaClass;

fn scan(form: &[u8], dimensions: &[(u8, u8, &[u8])]) -> ContainerScan<'static> {
    crate::test_support::dimensioned_feature_scan(0xae, SchemaClass::Surface, form, dimensions)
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
