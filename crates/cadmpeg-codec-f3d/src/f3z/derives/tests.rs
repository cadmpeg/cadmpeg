// SPDX-License-Identifier: Apache-2.0

use super::link_features;
use cadmpeg_ir::design::feature::{
    Feature, FeatureDefinition, FeatureOperation, OperationFamily, StoredOrigin,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::ids::ProductDefinitionId;

const SCOPE: &str = "f3d:Design/BulkStream.dat:design-parameter-scope#10";
const OTHER: &str = "f3d:Design/BulkStream.dat:design-parameter-scope#20";

fn feature(index: usize, operation: FeatureOperation, native_ref: Option<&str>) -> Feature {
    Feature {
        unstated: None,
        id: FeatureId::mint(format!("f3d:model:feature#{index}")).unwrap(),
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: native_ref.map(str::to_owned),
    }
}

fn stored(origin: StoredOrigin) -> FeatureOperation {
    FeatureOperation::Stored {
        bodies: Some(Vec::new()),
        tessellations: Vec::new(),
        origin,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }
}

fn definition() -> ProductDefinitionId {
    ProductDefinitionId::mint("f3d:model:product-definition#source").unwrap()
}

#[test]
fn derive_scope_links_only_its_base_stored_feature() {
    let scope = SCOPE.to_owned();
    let mut features = vec![
        feature(0, stored(StoredOrigin::Base {}), Some(SCOPE)),
        feature(1, stored(StoredOrigin::Base {}), Some(OTHER)),
        feature(2, stored(StoredOrigin::Snapshot {}), Some(SCOPE)),
        feature(
            3,
            FeatureOperation::unresolved(OperationFamily::Pattern),
            Some(SCOPE),
        ),
        feature(4, stored(StoredOrigin::Base {}), None),
    ];
    let linked = link_features(&mut features, &[&scope], &definition());
    assert_eq!(linked, vec![SCOPE.to_owned()]);
    let FeatureOperation::Stored {
        origin: StoredOrigin::Linked(link),
        ..
    } = &features[0].definition.operation
    else {
        panic!("the base feature of the scope is linked");
    };
    assert_eq!(link.document.as_ref().unwrap().definition, definition());
    assert_eq!(link.associative, Some(true));
    assert_eq!(link.native_ref.as_deref(), Some(SCOPE));
    assert!(link.source.is_none() && link.transform.is_none() && link.state.is_none());
    for index in [1, 4] {
        assert!(matches!(
            &features[index].definition.operation,
            FeatureOperation::Stored {
                origin: StoredOrigin::Base {},
                ..
            }
        ));
    }
    assert!(matches!(
        &features[2].definition.operation,
        FeatureOperation::Stored {
            origin: StoredOrigin::Snapshot {},
            ..
        }
    ));
    assert!(matches!(
        &features[3].definition.operation,
        FeatureOperation::Unresolved { .. }
    ));
}

#[test]
fn derive_scope_without_a_scope_row_links_nothing() {
    let mut features = vec![feature(0, stored(StoredOrigin::Base {}), Some(SCOPE))];
    assert!(link_features(&mut features, &[], &definition()).is_empty());
}
