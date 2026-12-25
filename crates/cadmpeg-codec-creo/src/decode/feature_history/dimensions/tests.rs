// SPDX-License-Identifier: Apache-2.0

use crate::test_support::blank_definition;
use std::collections::BTreeMap;

use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::AnnotationBuilder;

use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::Operation;
use crate::decode::parameter::ParameterReading;
use crate::decode::source_carriers::SourceUnitCarriers;

use super::super::dimensions::transfer_feature_dimensions;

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
