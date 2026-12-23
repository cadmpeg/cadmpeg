// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

use super::{DesignDerivedContext, ZERO_GUID};

fn record() -> serde_json::Value {
    cadmpeg_core::json!({
        "id": "f3d:Design/BulkStream.dat:design-derived-context#900",
        "byte_offset": 900,
        "record_index": 40,
        "ordinal": 1,
        "source_name": "Source v17",
        "source_asset": "11111111-2222-4333-8444-555555555555",
        "source_version_urn": "urn:example:file?version=17",
        "scopes": [
            { "scope_record_index": 41 },
            {
                "scope_record_index": 42,
                "sources": [
                    { "kind": "body", "record_index": 855, "in_source_document": true },
                    { "kind": "sketch", "record_index": 860, "in_source_document": false },
                    { "kind": "body", "record_index": 861 },
                    null
                ]
            }
        ]
    })
}

fn read(value: serde_json::Value) -> Result<DesignDerivedContext, serde_json::Error> {
    json::from_value(value)
}

#[test]
fn a_derived_context_keeps_its_fields_in_the_native_namespace() {
    let context = read(record()).unwrap();
    assert_eq!(json::to_value(&context).unwrap(), record());
    let mut least = record();
    for key in ["source_asset", "source_version_urn"] {
        least.as_object_mut().unwrap().remove(key);
    }
    least["scopes"] = cadmpeg_core::json!([]);
    let context = read(least.clone()).unwrap();
    assert_eq!(json::to_value(&context).unwrap(), least);
}

#[test]
fn a_derived_context_off_its_rules_is_refused() {
    let scope = |index: u32| cadmpeg_core::json!({ "scope_record_index": index });
    let no_body = cadmpeg_core::json!([{
        "scope_record_index": 41,
        "sources": [{ "kind": "body", "record_index": 0, "in_source_document": true }]
    }]);
    for (key, value) in [
        (
            "id",
            cadmpeg_core::json!("f3d:Design/BulkStream.dat:design-derived-context#901"),
        ),
        ("record_index", cadmpeg_core::json!(0)),
        ("source_name", cadmpeg_core::json!(" ")),
        ("source_asset", cadmpeg_core::json!(ZERO_GUID)),
        ("source_asset", cadmpeg_core::json!("")),
        (
            "source_asset",
            cadmpeg_core::json!("11111111-2222-4333-8444-55555555555g"),
        ),
        ("source_version_urn", cadmpeg_core::json!("")),
        ("scopes", cadmpeg_core::json!([scope(0)])),
        ("scopes", cadmpeg_core::json!([scope(40)])),
        ("scopes", cadmpeg_core::json!([scope(41), scope(41)])),
        ("scopes", no_body),
        ("other", cadmpeg_core::json!(1)),
    ] {
        let mut changed = record();
        changed[key] = value.clone();
        assert!(read(changed).is_err(), "{key}: {value}");
    }
}

#[test]
fn a_record_with_a_cloud_file_and_no_asset_settles_no_source_element() {
    let mut changed = record();
    changed.as_object_mut().unwrap().remove("source_asset");
    assert!(read(changed.clone()).is_err());
    let sources = changed["scopes"][1]["sources"].as_array_mut().unwrap();
    for source in sources
        .iter_mut()
        .filter_map(|source| source.as_object_mut())
    {
        source.remove("in_source_document");
    }
    assert!(read(changed.clone()).is_ok());
    let mut key = record();
    key.as_object_mut().unwrap().remove("source_asset");
    key.as_object_mut().unwrap().remove("source_version_urn");
    assert!(read(key).is_ok());
}
