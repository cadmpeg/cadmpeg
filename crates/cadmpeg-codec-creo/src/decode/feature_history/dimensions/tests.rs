// SPDX-License-Identifier: Apache-2.0

use crate::test_support::blank_definition;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::AnnotationBuilder;

use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::Operation;
use crate::decode::parameter::ParameterReading;
use crate::decode::source_carriers::SourceUnitCarriers;

use super::super::dimensions::{
    feature_dimension_parameter_row_id, planned_feature_dimension_parameter_ids,
    transfer_feature_dimensions,
};

fn layout_key() -> cadmpeg_ir::design::ids::SketchId {
    cadmpeg_ir::design::ids::SketchId::mint("creo:model:sketch#917".to_string())
        .expect("valid test identity")
}

#[test]
fn dimension_row_identity_appends_occurrence_suffix() {
    let sketch = layout_key();
    assert_eq!(
        feature_dimension_parameter_row_id(&sketch, 3, Some(1))
            .expect("service ID")
            .expect("valid ID")
            .as_str(),
        "creo:featdefs:parameter#917:3:2"
    );
}

/// The records of features with `ids`.
fn features(ids: &[&str]) -> SourceUnitCarriers {
    let mut carriers = SourceUnitCarriers::default();
    for id in ids {
        carriers
            .admit_feature(FeatureRecord::new(
                FeatureId::mint((*id).to_owned()).expect("feature ID"),
                Operation::Native {
                    kind: "test".to_owned(),
                },
            ))
            .expect("feature");
    }
    carriers
}

/// Definition 917 with one resolved linear dimension.
fn one_dimension_definition(owner: Option<u32>) -> crate::feature::definitions::FeatureDefinition {
    crate::feature::definitions::FeatureDefinition {
        dimensions: Some(crate::feature::definitions::FeatureDimensionTable {
            declared_count: 1,
            entity_ref: None,
            rows: vec![crate::feature::definitions::FeatureDimension {
                dimension_type: 2,
                value: crate::feature::definitions::DimensionValue::Resolved(5.0),
                value_body: Vec::new(),
                direction_byte: 0,
                auxiliary_value: None,
                auxiliary_body: Vec::new(),
                external_id: 3,
                references: None,
                offset: 10,
            }],
            offset: 9,
        }),
        offset: 8,
        ..blank_definition(917, owner)
    }
}

fn one_dimension_transfer() -> (crate::container::ContainerScan<'static>, SourceUnitCarriers) {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features
        .definitions
        .push(one_dimension_definition(None));
    (scan, features(&["creo:model:sketch_feature#917"]))
}

fn transfer(
    scan: &crate::container::ContainerScan<'_>,
    carriers: &mut SourceUnitCarriers,
) -> Result<(usize, BTreeMap<String, ParameterId>), cadmpeg_core::CodecError> {
    crate::decode::with_service_context(|ctx| {
        transfer_feature_dimensions(ctx, scan, &mut AnnotationBuilder::new(), carriers)
    })
}

/// Transfers the one-dimension scan with its row changed to a diameter of `value`.
fn diameter_transfer(value: f64) -> (crate::container::ContainerScan<'static>, SourceUnitCarriers) {
    let (mut scan, mut carriers) = one_dimension_transfer();
    let row = &mut scan.features.definitions[0]
        .dimensions
        .as_mut()
        .expect("dimensions")
        .rows[0];
    row.dimension_type = 4;
    row.value = crate::feature::definitions::DimensionValue::Resolved(value);
    transfer(&scan, &mut carriers).expect("dimensions transfer");
    (scan, carriers)
}

fn native_value(scan: &crate::container::ContainerScan<'_>) -> Option<f64> {
    scan.features.definitions[0]
        .dimensions
        .as_ref()
        .expect("dimensions")
        .rows[0]
        .value
        .resolved()
}

#[test]
fn dimension_transfer_records_parameter_for_external_id() {
    let (scan, mut carriers) = one_dimension_transfer();
    let (transferred, parameters) =
        transfer(&scan, &mut carriers).expect("transfer the feature dimensions");
    assert_eq!(transferred, 1);
    assert_eq!(
        parameters.get("d3").map(ParameterId::as_str),
        Some("creo:featdefs:parameter#917:3")
    );
    assert_eq!(carriers.parameters().len(), 1);
}

#[test]
fn planned_dimension_ids_cover_owned_dimension_row() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features
        .definitions
        .push(one_dimension_definition(Some(40)));
    assert_eq!(planned_feature_dimension_parameter_ids(&scan).len(), 1);
}

#[test]
fn dimension_transfer_rejects_duplicate_owner_feature_ids() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.rows.push(crate::feature::rows::FeatureRow {
        feature_id: 40,
        root_schema_class: Some(crate::feature::schema::SchemaClass::Section),
        stream_offset: 0,
        body: vec![0; 20].try_into().expect("row body"),
        body_offset: 0,
        offset: 0,
    });
    scan.features
        .definitions
        .push(one_dimension_definition(Some(40)));

    assert_eq!(
        planned_feature_dimension_parameter_ids(&scan),
        BTreeSet::from([
            ParameterId::mint("creo:featdefs:parameter#917:3".to_string())
                .expect("identity grammar")
        ])
    );

    let mut carriers = features(&["creo:model:feature#40"; 2]);

    let (transferred, _) = transfer(&scan, &mut carriers).expect("valid test fixture");

    assert_eq!(transferred, 1);
}

#[test]
fn relation_coverage_refuses_rows_above_declared_empty_table() {
    let table = crate::feature::definitions::FeatureRelationTable {
        rows_end: None,
        declared_count: 1,
        entity_ref: None,
        rows: vec![crate::feature::definitions::FeatureRelation {
            relation_id: 1,
            used: 1,
            operands: Vec::new(),
            operand_vectors: None,
            sign: 0,
            dimension_id: 0,
            relation_type: 0,
            body: Vec::new(),
            offset: 0,
        }],
        skamps: None,
        triples: None,
        offset: 0,
    };
    assert!(matches!(
        super::feature_relation_table_missing_rows(&table),
        Err(cadmpeg_core::CodecError::Malformed(_))
    ));
}

#[test]
fn diameter_parameter_doubles_the_native_radius() {
    let (scan, carriers) = diameter_transfer(7.0);
    assert_eq!(
        carriers.parameters()[0].reading,
        Some(ParameterReading::Length(
            cadmpeg_ir::scalar::Length::new(14.0).expect("diameter")
        ))
    );
    assert_eq!(native_value(&scan), Some(7.0));
    assert!(super::diameter_projection_loss(&scan).is_none());
}

#[test]
fn diameter_overflow_retains_a_native_value_and_reports_loss() {
    let (scan, carriers) = diameter_transfer(f64::MAX);
    assert_eq!(carriers.parameters()[0].reading, None);
    assert_eq!(native_value(&scan), Some(f64::MAX));
    assert_eq!(
        super::diameter_projection_loss(&scan)
            .expect("projection loss")
            .code,
        crate::loss::CreoLossCode::SectionDiameterValueUnresolved.kind()
    );
}
