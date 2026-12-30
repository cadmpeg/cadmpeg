// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

use super::{DesignDerivedContext, ZERO_GUID};

fn record() -> serde_json::Value {
    cadmpeg_core::json!({
        "id": "f3d:Design/BulkStream.dat:design-derived-context#900",
        "external_derived": true,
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
                    { "kind": "body", "record_index": 855, "matches_source_identity": true },
                    { "kind": "sketch", "record_index": 860, "matches_source_identity": false,
                      "other_identity": { "occurrence": 7 } },
                    { "kind": "body", "record_index": 861, "other_identity": { "file": {
                        "segment": 0, "asset": ZERO_GUID,
                        "version_urn": "urn:example:file?version=3" } } },
                    { "kind": "body", "record_index": 862, "other_identity": { "file": {
                        "segment": 5, "asset": ZERO_GUID } } },
                    null
                ]
            }
        ],
        "component_scopes": [43, 44],
        "component_sources": [
            [{ "kind": "occurrence", "record_index": 77, "matches_source_identity": true }]
        ],
        "listed_sources": [{
            "source": { "kind": "component", "record_index": 78, "matches_source_identity": true },
            "local_record_index": 90
        }]
    })
}

fn read(value: serde_json::Value) -> Result<DesignDerivedContext, serde_json::Error> {
    json::from_value(value)
}

/// Whether the value reads as JSON and breaks a rule of the record.
fn refused(value: serde_json::Value) -> bool {
    read(value).is_err_and(|error| error.is_data())
}

#[test]
fn a_derived_context_keeps_its_fields_in_the_native_namespace() {
    let context = read(record()).unwrap();
    assert_eq!(json::to_value(&context).unwrap(), record());
    let mut least = record();
    for key in [
        "external_derived",
        "source_asset",
        "source_version_urn",
        "component_scopes",
        "component_sources",
        "listed_sources",
    ] {
        least.as_object_mut().unwrap().remove(key);
    }
    least["scopes"] = cadmpeg_core::json!([]);
    let context = read(least.clone()).unwrap();
    assert_eq!(json::to_value(&context).unwrap(), least);
}

#[test]
fn only_a_derived_context_without_a_scope_states_an_empty_body_container() {
    let mut empty = cadmpeg_core::json!({
        "id": "f3d:Design/BulkStream.dat:design-derived-context#900",
        "empty_body_container": true, "byte_offset": 900, "record_index": 40, "ordinal": 1,
        "source_name": "Source v17", "scopes": []
    });
    let context = read(empty.clone()).unwrap();
    assert_eq!(json::to_value(&context).unwrap(), empty);
    let mut external = empty.clone();
    external["external_derived"] = cadmpeg_core::json!(true);
    assert!(refused(external));
    empty["scopes"] = cadmpeg_core::json!([{ "scope_record_index": 41 }]);
    assert!(refused(empty));
}

#[test]
fn a_derived_context_off_its_rules_is_refused() {
    let scope = |index: u32| cadmpeg_core::json!({ "scope_record_index": index });
    let no_body = cadmpeg_core::json!([{
        "scope_record_index": 41,
        "sources": [{ "kind": "body", "record_index": 0, "matches_source_identity": true }]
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
        ("source_version_urn", cadmpeg_core::json!(" ")),
        ("scopes", cadmpeg_core::json!([scope(0)])),
        ("scopes", cadmpeg_core::json!([scope(40)])),
        ("scopes", cadmpeg_core::json!([scope(41), scope(41)])),
        ("scopes", no_body),
        ("source_asset", serde_json::Value::Null),
        ("source_version_urn", serde_json::Value::Null),
        (
            "scopes",
            cadmpeg_core::json!([{ "scope_record_index": 41, "other": 1 }]),
        ),
        ("component_scopes", cadmpeg_core::json!([0])),
        ("component_scopes", cadmpeg_core::json!([])),
        ("component_sources", cadmpeg_core::json!([])),
        (
            "component_sources",
            cadmpeg_core::json!([[{ "kind": "occurrence", "record_index": 0 }]]),
        ),
        (
            "component_sources",
            cadmpeg_core::json!([[{ "kind": "body", "record_index": 77 }]]),
        ),
        ("component_sources", cadmpeg_core::json!([[]])),
        (
            "listed_sources",
            cadmpeg_core::json!([{ "source": { "kind": "body", "record_index": 78 },
                "local_record_index": 90 }]),
        ),
        (
            "listed_sources",
            cadmpeg_core::json!([{ "source": { "kind": "joint", "record_index": 78 },
                "local_record_index": 0 }]),
        ),
        (
            "scopes",
            cadmpeg_core::json!([{ "scope_record_index": 41, "sources": [
                { "kind": "occurrence", "record_index": 77 }
            ] }]),
        ),
        ("component_scopes", cadmpeg_core::json!([40])),
        ("component_scopes", cadmpeg_core::json!([41])),
        ("component_scopes", cadmpeg_core::json!([43, 43])),
        ("other", cadmpeg_core::json!(1)),
    ] {
        let mut changed = record();
        changed[key] = value.clone();
        assert!(refused(changed), "{key}: {value}");
    }
}

#[test]
fn a_source_element_off_its_rules_is_refused() {
    for (key, value) in [
        ("matches_source_identity", serde_json::Value::Null),
        ("other_identity", serde_json::Value::Null),
        ("other_identity", cadmpeg_core::json!({ "occurrence": 7 })),
        ("kind", cadmpeg_core::json!("face")),
        ("other", cadmpeg_core::json!(1)),
    ] {
        let mut changed = record();
        changed["scopes"][1]["sources"][0][key] = value.clone();
        assert!(refused(changed), "{key}: {value}");
    }
}

#[test]
fn a_cloud_file_that_an_element_does_not_store_has_no_null_in_its_place() {
    let mut changed = record();
    changed["scopes"][1]["sources"][3]["other_identity"]["file"]["version_urn"] =
        serde_json::Value::Null;
    assert!(read(record()).is_ok() && refused(changed));
}

#[test]
fn a_record_without_an_asset_or_a_cloud_file_has_no_null_in_its_place() {
    for key in ["source_asset", "source_version_urn"] {
        let mut changed = record();
        changed["scopes"] = cadmpeg_core::json!([]);
        changed.as_object_mut().unwrap().remove(key);
        assert!(read(changed.clone()).is_ok(), "{key}");
        changed[key] = serde_json::Value::Null;
        assert!(refused(changed), "{key}");
    }
}

#[test]
fn a_record_with_a_cloud_file_and_no_asset_compares_no_source_element() {
    let mut changed = record();
    changed.as_object_mut().unwrap().remove("source_asset");
    assert!(refused(changed.clone()));
    let sources = changed["scopes"][1]["sources"].as_array_mut().unwrap();
    for source in sources
        .iter_mut()
        .filter_map(|source| source.as_object_mut())
    {
        source.remove("matches_source_identity");
    }
    assert!(read(changed.clone()).is_ok());
    let mut key = record();
    key.as_object_mut().unwrap().remove("source_asset");
    key.as_object_mut().unwrap().remove("source_version_urn");
    assert!(read(key.clone()).is_ok());
    key["scopes"][1]["sources"][3]["matches_source_identity"] = cadmpeg_core::json!(false);
    assert!(refused(key.clone()));
    key["source_asset"] = record()["source_asset"].clone();
    assert!(read(key).is_ok());
}
