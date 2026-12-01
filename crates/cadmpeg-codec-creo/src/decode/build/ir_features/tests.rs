// SPDX-License-Identifier: Apache-2.0

use super::{
    commit_regeneration_edges, compose_feature_id, emit_model_features, listings,
    refresh_feature_outputs, Listing,
};
use crate::container::ContainerScan;
use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::Operation;
use crate::decode::source_carriers::SourceUnitCarriers;

fn feature_record(id: &str) -> FeatureRecord {
    FeatureRecord::new(
        cadmpeg_ir::features::FeatureId::mint(id).expect("identity grammar"),
        Operation::StoredGeometry,
    )
}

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
fn regeneration_edge_commit_installs_feature_parent() {
    let parent = feature_record("creo:model:feature#40");
    let mut child = feature_record("creo:model:feature#41");
    child.copy.ordinal = 1;
    let edge = (child.id.clone(), parent.id.clone());
    let mut features = [parent, child];
    let refused = commit_regeneration_edges(&mut features, vec![edge]);
    assert_eq!(
        features[1].copy.regeneration_parent.as_ref(),
        Some(&features[0].id)
    );
    assert_eq!(features[0].copy.regeneration_parent, None);
    assert!(refused.is_empty());
}

#[test]
fn regeneration_edge_commit_refuses_a_parent_that_does_not_precede_its_child() {
    for ordinal in [0, 1] {
        let mut parent = feature_record("creo:model:feature#40");
        parent.copy.ordinal = ordinal;
        let child = feature_record("creo:model:feature#41");
        let edge = (child.id.clone(), parent.id.clone());
        let mut features = [parent, child];
        let refused = commit_regeneration_edges(&mut features, vec![edge]);
        assert!(features
            .iter()
            .all(|feature| feature.copy.regeneration_parent.is_none()));
        let [(child, parent, reason)] = refused.as_slice() else {
            panic!("one refused edge");
        };
        assert_eq!((child, parent), (&features[1].id, &features[0].id));
        assert!(reason.ends_with(
            "parent feature `creo:model:feature#40` does not precede child `creo:model:feature#41`"
        ));
    }
}

#[test]
fn feature_output_refresh_preserves_feature_order() {
    let scan = crate::test_support::empty_container_scan();
    let mut carriers = SourceUnitCarriers::default();
    let mut feature = feature_record("creo:model:feature#40");
    feature.copy.ordinal = 3;
    carriers.admit_feature(feature).expect("feature admission");
    crate::decode::with_service_context(|ctx| {
        refresh_feature_outputs(
            ctx,
            &scan,
            &cadmpeg_ir::document::CadIr::empty(),
            &mut carriers,
        )
    })
    .expect("output update");
    assert_eq!(carriers.features()[0].copy.ordinal, 3);
    assert!(carriers.features()[0].outputs.is_empty());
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

#[test]
fn native_row_feature_derives_name() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.rows.push(one_feature_row());
    let carriers = emitted_features(&scan);
    assert_eq!(
        carriers.features()[0].copy.label.as_deref(),
        Some("Native Feature id 40")
    );
}

#[test]
fn recipe_source_tag_names_recipe() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features
        .operations
        .push(crate::feature::operations::FeatureOperation {
            feature_id: 40,
            kind: crate::feature::operations::OperationKind::Extrude,
            name: crate::feature::operations::OperationName::Derived,
            recipe: crate::feature::operations::RecipeResolution::Resolved(
                crate::feature::operations::FeatureRecipe::ProtrudeExtrude,
            ),
            display_state_conflict: false,
            depdb: None,
            offset: 0,
        });
    let carriers = emitted_features(&scan);
    assert_eq!(
        carriers.features()[0].copy.source_tag.as_deref(),
        Some("protextrude")
    );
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
