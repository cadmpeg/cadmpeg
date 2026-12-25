// SPDX-License-Identifier: Apache-2.0

use super::{listings, Listing};

fn row(feature_id: u32) -> crate::feature::rows::FeatureRow {
    crate::feature::rows::FeatureRow {
        feature_id,
        body_offset: 30,
        offset: 20,
        ..crate::test_support::feature_row(40, None)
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
