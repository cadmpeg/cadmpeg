// SPDX-License-Identifier: Apache-2.0

use crate::bytes::test_support::assert_value_refused;
use cadmpeg_core::serde_erase::json;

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
            &invalid,
            "channels and channel_guid_offsets",
        );
    }
    for guid in ["", "11111111-2222-3333-4444-55555555555z"] {
        let mut invalid = wire.clone();
        invalid["channels"]["Appearance"] = cadmpeg_core::json!(guid);
        assert_value_refused::<crate::records::act::ActEntity>(&invalid, "GUID");
    }
    let mut invalid = wire;
    invalid["channels"] = cadmpeg_core::json!({});
    assert!(json::from_value::<crate::records::act::ActEntity>(invalid).is_err());
}
