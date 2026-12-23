// SPDX-License-Identifier: Apache-2.0

use super::{
    DesignComponentInsertConstruction, DesignComponentInsertConstructionWire,
    DesignComponentOccurrence, DesignComponentOccurrenceWire, COMPONENT_INSERT_CLONE_COUNT,
    COMPONENT_OCCURRENCE_CLONE_COUNT,
};
use cadmpeg_core::serde_erase::json;

fn occurrence(explicit: bool) -> DesignComponentOccurrence {
    let placement = if explicit {
        r#","occurrence_ordinal":2,"transform":[[1.0,0.0,0.0,2.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]],"transform_offset":219,"owner_entity":3,"owner_entity_offset":357"#
    } else {
        r#","occurrence_ordinal":1,"owner_entity":3,"owner_entity_offset":229"#
    };
    serde_json::from_str(&format!(
        r#"{{"id":"f3d:native:occurrence#0","class_tag":"292","record_index":1,"byte_offset":10,"component_record_index":2,"component_guid":"aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee","component_guid_offset":58,"occurrence_guid":"ffffffff-bbbb-4ccc-8ddd-eeeeeeeeeeee","occurrence_guid_offset":134{placement}}}"#
    ))
    .unwrap()
}

#[test]
fn component_occurrence_borrowed_wire_matches_owned_wire_bytes() {
    for record in [occurrence(false), occurrence(true)] {
        let owned = DesignComponentOccurrenceWire::from(record.clone());
        assert_eq!(
            json::to_vec(&record).unwrap(),
            json::to_vec(&owned).unwrap()
        );
    }
}

#[test]
fn component_occurrence_native_retained_limit_refuses_before_record_clone() {
    let record = occurrence(true);
    crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &record,
        "design_component_occurrences",
        &COMPONENT_OCCURRENCE_CLONE_COUNT,
    );
}

fn component_insert() -> DesignComponentInsertConstruction {
    serde_json::from_str(
        r#"{"relation_record_index":1,"carrier_record_index":2,"neutron_role":"role","neutron_role_offset":30,"transform":[[1.0,0.0,0.0,2.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]],"transform_offset":50,"carrier_transform_offset":40}"#,
    )
    .unwrap()
}

#[test]
fn component_insert_borrowed_wire_matches_owned_wire_bytes() {
    for record in [
        component_insert(),
        serde_json::from_str(
            r#"{"relation_record_index":1,"carrier_record_index":2,"neutron_role":"role","neutron_role_offset":30,"occurrence_key":"66666666-7777-8888-9999-aaaaaaaaaaaa","occurrence_key_offset":120,"transform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]}"#,
        )
        .unwrap(),
        serde_json::from_str(
            r#"{"relation_record_index":1,"carrier_record_index":2,"neutron_role":"role","neutron_role_offset":30,"transform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]}"#,
        )
        .unwrap(),
    ] {
        let owned = DesignComponentInsertConstructionWire::from(record.clone());
        assert_eq!(
            json::to_vec(&record).unwrap(),
            json::to_vec(&owned).unwrap()
        );
    }
}

#[test]
fn component_insert_native_retained_limit_refuses_before_record_clone() {
    let construction = component_insert();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:component-insert#0",
        &construction,
        "design_parameter_scopes",
        &COMPONENT_INSERT_CLONE_COUNT,
    );
}

#[test]
fn typed_component_occurrence_wire_retains_offsets_and_native_fields() {
    for (explicit, owner_offset) in [(false, 299_u64), (false, 298), (true, 426)] {
        let mut wire = json::to_value(occurrence(explicit)).unwrap();
        wire["component_guid_offset"] = (10 + 88).into();
        wire["occurrence_guid_offset"] = (10 + 164).into();
        wire["owner_entity_offset"] = (10 + owner_offset).into();
        wire["owner_type_guid"] = super::OCCURRENCE_OWNER_TYPE_GUID.into();
        wire["path_discriminator"] = 3.into();
        if explicit {
            wire["transform_offset"] = (10 + 288).into();
        }
        let record: DesignComponentOccurrence = json::from_value(wire.clone()).unwrap();
        assert_eq!(json::to_value(&record).unwrap(), wire);
        let owned = DesignComponentOccurrenceWire::from(record.clone());
        assert_eq!(
            json::to_vec(&record).unwrap(),
            json::to_vec(&owned).unwrap()
        );
        wire["owner_entity_offset"] = (12 + owner_offset).into();
        assert!(json::from_value::<DesignComponentOccurrence>(wire).is_err());
    }
}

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

fn assert_absent_derived_key<T: serde::de::DeserializeOwned + serde::Serialize>(
    absent: &str,
    explicit_null: &str,
) {
    let decoded: T = serde_json::from_str(absent).unwrap();
    assert_eq!(
        json::to_value(decoded).unwrap(),
        serde_json::from_str::<serde_json::Value>(absent).unwrap()
    );
    assert!(serde_json::from_str::<T>(explicit_null).is_err());
}

#[test]
fn derived_instance_optional_keys_use_canonical_absence() {
    use super::{
        DesignDerivedInstanceReference, DesignDerivedInstanceRelation, DesignDerivedInstanceSource,
    };

    assert_absent_derived_key::<DesignDerivedInstanceReference>(
        r#"{"target":7}"#,
        r#"{"target":7,"type_guid":null}"#,
    );
    assert_absent_derived_key::<DesignDerivedInstanceSource>(
        r#"{"reference":{"target":7}}"#,
        r#"{"reference":{"target":7},"relation":null}"#,
    );
    assert_absent_derived_key::<DesignDerivedInstanceRelation>(
        r#"{"carrier_reference":{"target":1},"middle_reference":{"target":2},"scope_reference":{"target":3}}"#,
        r#"{"carrier_reference":{"target":1},"middle_reference":{"target":2},"scope_reference":{"target":3},"carrier":null}"#,
    );
    let reference = cadmpeg_core::json!({
        "target":7,"type_guid":"aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
    });
    let decoded: DesignDerivedInstanceReference = json::from_value(reference.clone()).unwrap();
    assert_eq!(json::to_value(decoded).unwrap(), reference);
    let relation = cadmpeg_core::json!({
        "carrier_reference":{"target":1},
        "middle_reference":{"target":2},
        "scope_reference":{"target":3},
        "carrier":{
            "component_record_index":4,
            "component_guid":"aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
            "occurrence_guid":"ffffffff-bbbb-4ccc-8ddd-eeeeeeeeeeee",
            "transform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]
        }
    });
    let decoded: DesignDerivedInstanceRelation = json::from_value(relation.clone()).unwrap();
    assert_eq!(json::to_value(decoded).unwrap(), relation);
    let source = cadmpeg_core::json!({"reference":{"target":7},"relation":relation});
    let decoded: DesignDerivedInstanceSource = json::from_value(source.clone()).unwrap();
    assert_eq!(json::to_value(decoded).unwrap(), source);
}

#[test]
fn placed_occurrences_rewrite_their_mirror_seed() {
    use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
    let placed: super::DesignPlacedOccurrences = serde_json::from_str(
        r#"{"occurrences":["f3d:model:occurrence#copy"],"mirror_seed":"f3d:model:occurrence#seed"}"#,
    )
    .unwrap();
    let mut visited = Vec::new();
    let rewritten = crate::test_support::with_decode_context(|ctx| {
        placed
            .visit_identity_references(ctx, &mut |id| {
                visited.push(id.to_owned());
                Ok(())
            })
            .unwrap();
        let mut map = IdentityMap::new(|id: &str| Ok(id.replace("f3d:model", "f3d:member")));
        placed.rewrite_identities(ctx, &mut map).unwrap()
    });
    assert_eq!(
        visited,
        ["f3d:model:occurrence#copy", "f3d:model:occurrence#seed"]
    );
    assert_eq!(
        json::to_value(rewritten).unwrap(),
        cadmpeg_core::json!({
            "occurrences": ["f3d:member:occurrence#copy"],
            "mirror_seed": "f3d:member:occurrence#seed"
        })
    );
}
