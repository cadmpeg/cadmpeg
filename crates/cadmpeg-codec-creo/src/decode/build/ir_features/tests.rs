// SPDX-License-Identifier: Apache-2.0

use super::{compose_feature_id, emit_model_features, listings, Listing};
use crate::container::ContainerScan;
use crate::decode::operation::Operation;
use crate::decode::source_carriers::SourceUnitCarriers;

fn emitted_features(scan: &ContainerScan<'_>) -> SourceUnitCarriers {
    let mut carriers = SourceUnitCarriers::default();
    crate::decode::with_service_context(|ctx| {
        emit_model_features(
            ctx,
            scan,
            &cadmpeg_ir::document::CadIr::empty(),
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut carriers,
        )
    })
    .expect("model features");
    carriers
}

#[test]
fn model_feature_identity_composes_model_namespace() {
    let id = compose_feature_id(40).expect("model feature identity");
    assert_eq!(id.as_str(), "creo:model:feature#40");
}

#[test]
fn native_operation_feature_records_native_kind() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features
        .operations
        .push(crate::feature::operations::FeatureOperation {
            feature_id: 40,
            kind: crate::feature::operations::OperationKind::Native,
            name: crate::feature::operations::OperationName::Derived,
            recipe: crate::feature::operations::RecipeResolution::None,
            display_state_conflict: false,
            depdb: None,
            offset: 0,
        });
    let carriers = emitted_features(&scan);
    let [feature] = carriers.features() else {
        panic!("one native Feature expected");
    };
    assert_eq!(
        feature.operation,
        Operation::Native {
            kind: "Native Feature".to_string()
        }
    );
    assert!(feature.parameters.is_empty());
}

#[test]
fn native_row_feature_records_native_kind() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.rows.push(one_feature_row());
    let carriers = emitted_features(&scan);
    let [feature] = carriers.features() else {
        panic!("one row-native Feature expected");
    };
    assert_eq!(
        feature.operation,
        Operation::Native {
            kind: "Native Feature".to_string()
        }
    );
    assert!(feature.parameters.is_empty());
}

fn row(feature_id: u32) -> crate::feature::rows::FeatureRow {
    crate::feature::rows::FeatureRow {
        feature_id,
        ..one_feature_row()
    }
}

fn operation(feature_id: u32) -> crate::feature::operations::FeatureOperation {
    crate::feature::operations::FeatureOperation {
        feature_id,
        kind: crate::feature::operations::OperationKind::Native,
        name: crate::feature::operations::OperationName::Derived,
        recipe: crate::feature::operations::RecipeResolution::None,
        display_state_conflict: false,
        depdb: None,
        offset: 0,
    }
}

/// The operations keep their stored order, and a feature with rows alone
/// follows the last operation whose row precedes it.
#[test]
fn a_feature_with_rows_alone_follows_the_operations_whose_rows_precede_it() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.operations = [40, 12, 30].map(operation).to_vec();
    scan.features.rows = [7, 12, 8, 40, 8, 9].map(row).to_vec();
    let order = listings(&scan.features)
        .into_iter()
        .map(|listing| match listing {
            Listing::Operation(operation) => operation.feature_id,
            Listing::Row(row) => row.feature_id,
        })
        .collect::<Vec<_>>();
    assert_eq!(order, [7, 40, 12, 8, 9, 30]);
}

fn one_feature_row() -> crate::feature::rows::FeatureRow {
    crate::feature::rows::FeatureRow {
        feature_id: 40,
        root_schema_class: None,
        stream_offset: 0,
        body: vec![0; 2].try_into().expect("row body"),
        body_offset: 30,
        offset: 20,
    }
}
