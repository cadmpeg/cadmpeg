// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

#[test]
fn derived_instance_optional_keys_distinguish_omission_values_and_null() {
    use super::{
        DesignDerivedInstanceReference, DesignDerivedInstanceRelation, DesignDerivedInstanceSource,
    };
    let reference = cadmpeg_core::json!({"target": 7});
    let mut relation = cadmpeg_core::json!({
        "carrier_reference": {"target": 8},
        "middle_reference": {"target": 9},
        "scope_reference": {"target": 10}
    });
    let mut source = cadmpeg_core::json!({"reference": reference});
    assert!(
        json::from_value::<DesignDerivedInstanceReference>(reference)
            .unwrap()
            .type_guid
            .is_none()
    );
    assert!(
        json::from_value::<DesignDerivedInstanceRelation>(relation.clone())
            .unwrap()
            .carrier
            .is_none()
    );
    assert!(
        json::from_value::<DesignDerivedInstanceSource>(source.clone())
            .unwrap()
            .relation
            .is_none()
    );
    let typed =
        cadmpeg_core::json!({"target": 7, "type_guid": "11111111-1111-1111-1111-111111111111"});
    assert!(json::from_value::<DesignDerivedInstanceReference>(typed)
        .unwrap()
        .type_guid
        .is_some());
    source["relation"] = relation.clone();
    assert!(
        json::from_value::<DesignDerivedInstanceSource>(source.clone())
            .unwrap()
            .relation
            .is_some()
    );
    source["relation"] = serde_json::Value::Null;
    relation["carrier"] = serde_json::Value::Null;
    for (key, error) in [
        (
            "type_guid",
            json::from_value::<DesignDerivedInstanceReference>(
                cadmpeg_core::json!({"target": 7, "type_guid": null}),
            )
            .unwrap_err(),
        ),
        (
            "carrier",
            json::from_value::<DesignDerivedInstanceRelation>(relation).unwrap_err(),
        ),
        (
            "relation",
            json::from_value::<DesignDerivedInstanceSource>(source).unwrap_err(),
        ),
    ] {
        assert!(error.to_string().starts_with(&format!("{key}:")));
    }
}
