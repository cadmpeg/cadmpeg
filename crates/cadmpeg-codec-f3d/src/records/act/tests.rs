// SPDX-License-Identifier: Apache-2.0

use crate::records::act::{
    ActChannelGroup, ActComponentLayout, ActComponentLink, ActEntity, ActGuid, ActRegistryChannel,
    ActRegistryFlag, ActTableReference,
};
use crate::records::identity::Located;
use crate::test_support::assert_value_refused;
use cadmpeg_core::serde_erase::json;
use std::collections::BTreeMap;

const GUID: &str = "01234567-89ab-cdef-0123-456789abcdef";

#[test]
fn act_guid_borrowed_wire_matches_owned_wire_bytes() {
    let guid = ActGuid::new("f3d:native:act-guid#20".into(), 20, 3, GUID.into()).unwrap();
    let owned = super::ActGuidWire::from(guid.clone());
    assert_eq!(json::to_vec(&guid).unwrap(), json::to_vec(&owned).unwrap());
}

#[test]
fn act_guid_native_retained_limit_refuses_before_guid_clone() {
    let guid = ActGuid::new("f3d:native:act-guid#20".into(), 20, 3, GUID.into()).unwrap();
    let stored = crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &guid,
        "act_guids",
        &super::ACT_GUID_CLONE_COUNT,
    );
    assert_eq!(stored, json::to_value(&guid).unwrap());
}

#[test]
fn act_table_reference_borrowed_wire_matches_owned_wire_bytes() {
    let reference =
        ActTableReference::new("f3d:native:act-table-reference#20".into(), 3, 20, 7).unwrap();
    let owned = super::ActTableReferenceWire::from(reference.clone());
    assert_eq!(
        json::to_vec(&reference).unwrap(),
        json::to_vec(&owned).unwrap()
    );
}

#[test]
fn act_table_reference_native_retained_limit_refuses_before_id_clone() {
    let reference =
        ActTableReference::new("f3d:native:act-table-reference#20".into(), 3, 20, 7).unwrap();
    let stored = crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &reference,
        "act_table_references",
        &super::ACT_TABLE_REFERENCE_CLONE_COUNT,
    );
    assert_eq!(stored, json::to_value(&reference).unwrap());
}

#[test]
fn act_registry_channel_borrowed_wire_matches_owned_wire_bytes() {
    let channel = ActRegistryChannel::new(
        "f3d:native:act-registry-channel#20".into(),
        3,
        20,
        "Appearance".into(),
        GUID.into(),
    )
    .unwrap();
    let owned = super::ActRegistryChannelWire::from(channel.clone());
    assert_eq!(
        json::to_vec(&channel).unwrap(),
        json::to_vec(&owned).unwrap()
    );
}

#[test]
fn act_registry_channel_native_retained_limit_refuses_before_name_clone() {
    let channel = ActRegistryChannel::new(
        "f3d:native:act-registry-channel#20".into(),
        3,
        20,
        "Appearance".into(),
        GUID.into(),
    )
    .unwrap();
    let stored = crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &channel,
        "act_registry_channels",
        &super::ACT_REGISTRY_CHANNEL_CLONE_COUNT,
    );
    assert_eq!(stored, json::to_value(&channel).unwrap());
}

fn root_component_fixture() -> ActComponentLink {
    ActComponentLink::try_new(
        "f3d:native:act-component-link#20".into(),
        1,
        "261".to_owned().try_into().unwrap(),
        super::ActComponentReferences {
            instance_root: 2,
            tracked_entity: 3,
            components_root: 4,
        },
        ActRegistryFlag::Off,
        ActComponentLayout::new(20, "0_3".into(), "Root".into(), 1).unwrap(),
    )
    .unwrap()
}

#[test]
fn act_root_component_borrowed_wire_matches_owned_wire_bytes() {
    let root = root_component_fixture();
    let owned = super::ActComponentLinkWire::from(root.clone());
    assert_eq!(json::to_vec(&root).unwrap(), json::to_vec(&owned).unwrap());
}

#[test]
fn act_root_component_native_retained_limit_refuses_before_layout_clone() {
    let root = root_component_fixture();
    let stored = crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &root,
        "act_component_links",
        &super::ACT_COMPONENT_LINK_CLONE_COUNT,
    );
    assert_eq!(stored, json::to_value(&root).unwrap());
}

fn group() -> ActChannelGroup {
    ActChannelGroup::try_new(
        100,
        Some(200),
        "261".to_owned().try_into().unwrap(),
        BTreeMap::from([(
            "Appearance".into(),
            Located {
                value: GUID.to_owned().try_into().unwrap(),
                offset: 120,
            },
        )]),
        None,
    )
    .unwrap()
}

fn entity_fixture() -> ActEntity {
    ActEntity::try_new(
        "f3d:native:act-entity#7".into(),
        7,
        "0_1".into(),
        None,
        group(),
    )
    .unwrap()
}

#[test]
fn act_entity_borrowed_wire_matches_owned_wire_bytes() {
    let entity = entity_fixture();
    let owned = super::ActEntitySerde::from(entity.clone());
    assert_eq!(
        json::to_vec(&entity).unwrap(),
        json::to_vec(&owned).unwrap()
    );
}

#[test]
fn act_entity_native_retained_limit_refuses_before_channel_clone() {
    let entity = entity_fixture();
    let stored = crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &entity,
        "act_entities",
        &super::ACT_ENTITY_CLONE_COUNT,
    );
    assert_eq!(stored, json::to_value(&entity).unwrap());
}

#[test]
fn act_channels_reject_unpaired_keys_and_preserve_split_wire_maps() {
    let wire = cadmpeg_core::json!({
        "id": "stream:act-entity#7", "record_index": 7, "entity_id": "0_1",
        "in_table": false, "channel_class_tag": "261", "channel_record_index_offset": 100,
        "channel_entity_id_offset": 200,
        "channels": {"Appearance": "11111111-2222-3333-4444-555555555555"},
        "channel_guid_offsets": {"Appearance": 120}
    });
    let entity: crate::records::act::ActEntity = json::from_value(wire.clone()).unwrap();
    assert_eq!(json::to_value(entity).unwrap(), wire);
    for offsets in [
        cadmpeg_core::json!({}),
        cadmpeg_core::json!({"Material": 120}),
    ] {
        let mut invalid = wire.clone();
        invalid["channel_guid_offsets"] = offsets;
        assert_value_refused::<crate::records::act::ActEntity>(
            invalid,
            "channels and channel_guid_offsets",
        );
    }
    for guid in ["", "11111111-2222-3333-4444-55555555555z"] {
        let mut invalid = wire.clone();
        invalid["channels"]["Appearance"] = cadmpeg_core::json!(guid);
        assert_value_refused::<crate::records::act::ActEntity>(invalid, "GUID");
    }
    let mut invalid = wire;
    invalid["channels"] = cadmpeg_core::json!({});
    assert!(json::from_value::<crate::records::act::ActEntity>(invalid).is_err());
}
