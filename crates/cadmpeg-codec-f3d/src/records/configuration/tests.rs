// SPDX-License-Identifier: Apache-2.0

use super::{
    encode_configuration_payload, DesignConfiguration, DesignConfigurationWire,
    CONFIGURATION_CLONE_COUNT,
};
use crate::test_support::configuration_table::{object_target, table_document};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde_json::Value;

fn wire(kind: &str, payload: &Value) -> Value {
    let name = if kind == "rule" {
        "entry.dsgcfgrule"
    } else {
        "entry.dsgcfg"
    };
    json!({
        "id": crate::ids::configuration_entry_id(
            name,
            &cadmpeg_ir::identity_component!("configuration"),
        ),
        "entry_name": name,
        "kind": kind,
        "payload": payload,
    })
}

fn active_row() -> Value {
    json!({"record_index": 349, "table_id": "1", "row_id": "r"})
}

fn populated() -> Value {
    table_document(
        "1",
        &[("H", object_target("202", "UserParameterValue"))],
        &[("r", "Row", vec![])],
        &["r"],
    )
}

#[test]
fn configuration_borrowed_wire_matches_owned_wire_bytes() {
    let mut with_row = wire("table", &populated());
    with_row["active_row"] = active_row();
    for value in [
        wire("table", &json!({})),
        wire("table", &json!({"before": [1, null], "after": false})),
        with_row,
        wire("rule", &json!({"when": {"x": [1, 2]}, "activate": "a"})),
    ] {
        let record: DesignConfiguration = json::from_value(value.clone()).unwrap();
        let owned = DesignConfigurationWire::from(record.clone());
        assert_eq!(
            json::to_vec(&record).unwrap(),
            json::to_vec(&owned).unwrap()
        );
        assert_eq!(json::to_value(&record).unwrap(), value);
    }
    let name = "a 😀# b.dsgcfg";
    let mut escaped = wire("table", &json!({}));
    escaped["entry_name"] = json!(name);
    escaped["id"] = json!(crate::ids::configuration_entry_id(
        name,
        &cadmpeg_ir::identity_component!("configuration")
    ));
    let record: DesignConfiguration = json::from_value(escaped).unwrap();
    let owned = DesignConfigurationWire::from(record.clone());
    assert_eq!(
        json::to_vec(&record).unwrap(),
        json::to_vec(&owned).unwrap()
    );
}

#[test]
fn configuration_native_retained_limit_refuses_before_record_clone() {
    let record: DesignConfiguration = json::from_value(wire("table", &populated())).unwrap();
    crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &record,
        "design_configurations",
        &CONFIGURATION_CLONE_COUNT,
    );
}

#[test]
fn configuration_payload_is_retained_and_encoded_verbatim() {
    for payload in [
        json!({}),
        populated(),
        json!({"configurations": {"v": {}}, "active": "v"}),
        json!({"nested": [1, null, {"x": -0.0}], "text": "é"}),
    ] {
        let expected = wire("table", &payload.clone());
        let admitted: DesignConfiguration = json::from_value(expected.clone()).unwrap();
        assert_eq!(json::to_value(&admitted).unwrap(), expected);
        assert_eq!(
            json::from_slice::<Value>(
                &encode_configuration_payload(admitted.entry_name(), admitted.payload()).unwrap()
            )
            .unwrap(),
            payload
        );
    }
}

mod admission;
