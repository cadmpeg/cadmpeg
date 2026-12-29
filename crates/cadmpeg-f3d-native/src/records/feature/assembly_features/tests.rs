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

#[test]
fn a_moved_insert_carrier_requires_a_transform_that_only_the_scope_stores() {
    let insert = |x: f64, offsets: &[(&str, u64)], moved: Option<bool>| {
        let mut wire = cadmpeg_core::json!({
            "relation_record_index": 2,
            "carrier_record_index": 1,
            "neutron_role": "11111111-1111-1111-1111-111111111111",
            "neutron_role_offset": 40,
            "transform": [
                [1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]
            ]
        });
        for (key, offset) in offsets {
            wire[*key] = cadmpeg_core::json!(offset);
        }
        if let Some(moved) = moved {
            wire["carrier_moved"] = cadmpeg_core::json!(moved);
        }
        json::from_value::<super::DesignComponentInsertConstruction>(wire)
    };
    let scope = ("transform_offset", 100);
    let carrier = ("carrier_transform_offset", 20);
    let moved = insert(5.0, &[scope], Some(true)).unwrap();
    assert!(moved.carrier_moved);
    assert_eq!(json::to_value(&moved).unwrap()["carrier_moved"], true);
    let still = insert(5.0, &[scope], None).unwrap();
    assert!(!still.carrier_moved);
    assert!(json::to_value(&still)
        .unwrap()
        .get("carrier_moved")
        .is_none());
    assert!(insert(5.0, &[scope, carrier], None).is_ok());
    assert!(insert(0.0, &[], None).is_ok());
    for refused in [
        insert(5.0, &[scope, carrier], Some(true)),
        insert(0.0, &[], Some(true)),
    ] {
        let error = refused.unwrap_err().to_string();
        assert!(error.contains("carrier_moved requires"), "{error}");
    }
}

#[test]
fn a_key_that_yields_requires_a_key() {
    let insert = |key: Option<&str>, yields: bool| {
        let mut wire = cadmpeg_core::json!({
            "relation_record_index": 2,
            "carrier_record_index": 1,
            "neutron_role": "11111111-1111-1111-1111-111111111111",
            "neutron_role_offset": 40,
            "transform": crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
            "key_yields": yields
        });
        if let Some(key) = key {
            wire["occurrence_key"] = cadmpeg_core::json!(key);
            wire["occurrence_key_offset"] = cadmpeg_core::json!(80);
        }
        json::from_value::<super::DesignComponentInsertConstruction>(wire)
    };
    let key = Some("66666666-7777-8888-9999-aaaaaaaaaaaa");
    assert!(insert(key, true).unwrap().key_yields);
    assert!(insert(None, false).is_ok());
    let error = insert(None, true).unwrap_err().to_string();
    assert!(
        error.contains("key_yields requires occurrence_key"),
        "{error}"
    );
}
