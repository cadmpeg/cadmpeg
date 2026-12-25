// SPDX-License-Identifier: Apache-2.0

use super::{encode_configuration_payload, DesignConfiguration};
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

fn populated() -> Value {
    table_document(
        "1",
        &[("H", object_target("202", "UserParameterValue"))],
        &[("r", "Row", vec![])],
        &["r"],
    )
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
