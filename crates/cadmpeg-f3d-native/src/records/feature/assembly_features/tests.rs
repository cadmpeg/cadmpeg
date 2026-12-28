// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

#[test]
fn unread_pose_record_indices_round_trip_and_empty_lists_are_omitted() {
    use super::{
        DesignComponentOccurrence, DesignComponentOccurrenceDraft,
        DesignComponentOccurrencePlacement,
    };
    let mut occurrence = DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
        id: "f3d:Design/BulkStream.dat:design-component-occurrence#10".to_owned(),
        class_tag: "290".to_owned().try_into().unwrap(),
        record_index: 10,
        byte_offset: 0,
        component_record_index: 159,
        component_guid: "2ad641b3-9ea3-4e5f-a4da-926c3faeccae"
            .to_owned()
            .try_into()
            .unwrap(),
        occurrence_guid: crate::records::mesh::DesignRelaxedGuidText::try_from(
            "9d257e32-3a1f-45da-bbec-cfc658b575dc".to_owned(),
        )
        .unwrap()
        .into(),
        placement: DesignComponentOccurrencePlacement::Base,
        owner_entity: 1,
    })
    .unwrap();
    let wire = json::to_value(&occurrence).unwrap();
    assert!(wire.get("unread_pose_records").is_none());
    assert_eq!(
        json::from_value::<DesignComponentOccurrence>(wire).unwrap(),
        occurrence
    );
    occurrence.unread_pose_records = vec![11, 12];
    let wire = json::to_value(&occurrence).unwrap();
    assert_eq!(wire["unread_pose_records"], cadmpeg_core::json!([11, 12]));
    assert_eq!(
        json::from_value::<DesignComponentOccurrence>(wire).unwrap(),
        occurrence
    );
    assert_eq!(occurrence.clone().unread_pose_records, [11, 12]);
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
