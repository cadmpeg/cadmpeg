// SPDX-License-Identifier: Apache-2.0

use crate::records::configuration::DesignConfiguration;
use cadmpeg_core::serde_erase::json;

#[test]
fn configuration_identity_scope_is_independent_of_its_source_entry_name() {
    let name = "Design/Config #1.dsgcfg";
    let valid = cadmpeg_core::json!({
        "id": "f3d:component-0@configuration:entry#Design/Config%20%231.dsgcfg",
        "entry_name": name, "kind": "table", "payload": {}
    });
    let record: DesignConfiguration = json::from_value(valid.clone()).unwrap();
    assert_eq!(json::to_value(record).unwrap(), valid);
    for id in [
        "f3d::entry#Design/Config%20%231.dsgcfg",
        "f3d:scope with space:entry#Design/Config%20%231.dsgcfg",
        "f3d:scope:extra:entry#Design/Config%20%231.dsgcfg",
        "other:configuration:entry#Design/Config%20%231.dsgcfg",
        "f3d:configuration:other#Design/Config%20%231.dsgcfg",
        "f3d:component-0@configuration:entry#Other.dsgcfg",
    ] {
        let mut invalid = valid.clone();
        invalid["id"] = id.into();
        assert!(
            json::from_value::<DesignConfiguration>(invalid).is_err(),
            "{id}"
        );
    }
}
