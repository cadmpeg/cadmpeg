// SPDX-License-Identifier: Apache-2.0

use super::{
    definition_id_counts, feature_sketch_record_id, model_sketch_id_with_counts,
    owning_feature_definition_ref_with_counts,
};

use crate::feature::definitions::{DefinitionIdentity, FeatureDefinition};
use crate::test_support::blank_definition;

#[test]
fn owning_definition_lookup_keeps_unique_owner_rule() {
    let mut scan = crate::test_support::empty_container_scan();
    let mut owned = blank_definition(0, None);
    owned.identity = DefinitionIdentity::Parsed {
        schema_id: std::num::NonZeroU32::new(17),
        owner_feature_id: Some(40),
    };
    scan.features.definitions.push(owned.clone());
    assert_eq!(
        owning_feature_definition_ref_with_counts(&scan, &definition_id_counts(&scan), 40)
            .as_deref(),
        Some("creo:featdefs:feature_definition#17")
    );
    scan.features.definitions.push(owned);
    assert_eq!(
        owning_feature_definition_ref_with_counts(&scan, &definition_id_counts(&scan), 40),
        None
    );
}

#[test]
fn a_definition_without_an_identifier_is_named_by_its_bound_owner_or_its_offset() {
    let names = |identity: DefinitionIdentity| {
        let mut scan = crate::test_support::empty_container_scan();
        scan.features.definitions.push(FeatureDefinition {
            identity,
            offset: 9,
            ..blank_definition(0, None)
        });
        let source = &scan.features.definitions[0];
        let counts = definition_id_counts(&scan);
        [
            feature_sketch_record_id(&counts, source),
            model_sketch_id_with_counts(&counts, source)
                .expect("build the model sketch identity")
                .as_str()
                .to_owned(),
        ]
    };
    assert_eq!(
        names(DefinitionIdentity::BoundOwner {
            schema_id: None,
            owner_feature_id: 40,
        }),
        ["creo:featdefs:sketch#40", "creo:model:sketch#40"]
    );
    assert_eq!(
        names(DefinitionIdentity::Parsed {
            schema_id: None,
            owner_feature_id: Some(40),
        }),
        [
            "creo:featdefs:sketch#offset:9",
            "creo:model:sketch#offset:9"
        ]
    );
}
