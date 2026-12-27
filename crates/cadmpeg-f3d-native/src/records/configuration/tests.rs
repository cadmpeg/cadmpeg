// SPDX-License-Identifier: Apache-2.0

use super::{encode_configuration_payload, DesignConfiguration};
use crate::records::test_support::{object_target, table_document};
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

#[test]
fn configuration_table_mutators_reject_duplicate_component_names() {
    let cell = json!({
        "columnId": {"typeName": "String", "value": "H"},
        "data": {
            "typeName": "autodesk.configuration:components.variant.expression-1.0.0",
            "value": {"expression": {"typeName": "String", "value": "10 mm"}}
        }
    });
    let row_data = json!({
        "name": "rowData",
        "type": "autodesk.configuration:components.rowData-1.0.0",
        "properties": {
            "rowCells": {"typeName": "map", "value": {"H": {"value": cell}}}
        }
    });
    let mut payload = table_document(
        "1",
        &[("H", object_target("202", "UserParameterValue"))],
        &[("r", "Row", vec![])],
        &["r"],
    )
    .as_object()
    .unwrap()
    .clone();
    payload["tables"][0]["rows"][0]["asset"]["components"]
        .as_array_mut()
        .unwrap()
        .extend([row_data.clone(), row_data]);
    assert!(super::table::AdmittedTables::admit(&payload)
        .tables
        .is_empty());
    let before = payload.clone();
    let changed = super::table::rewrite_expressions::<std::convert::Infallible>(
        &mut payload,
        |_, _, text| Ok(Some(format!("{text} * 2"))),
    )
    .unwrap();
    assert!(!changed);
    assert_eq!(payload, before);

    let row_def = json!({
        "name": "rowDefinition",
        "type": "autodesk.configuration:components.rowDefinition-1.0.0",
        "properties": {"id": {"typeName": "String", "value": "r"}}
    });
    payload["tables"][0]["rows"][0]["asset"]["components"]
        .as_array_mut()
        .unwrap()
        .extend([row_def.clone(), row_def]);
    let before = payload.clone();
    assert!(!super::table::rename_ids(
        &mut payload,
        0,
        ("1", "2"),
        ("r", "s")
    ));
    assert_eq!(
        payload["tables"][0]["rows"][0]["asset"]["attributes"]["pim:configuration:rowId"],
        before["tables"][0]["rows"][0]["asset"]["attributes"]["pim:configuration:rowId"]
    );
}

#[test]
fn configuration_table_mutators_report_missing_targets() {
    let mut payload = table_document(
        "1",
        &[("H", object_target("202", "UserParameterValue"))],
        &[("r", "Row", vec![])],
        &["r"],
    )
    .as_object()
    .unwrap()
    .clone();
    let before = payload.clone();
    assert!(!super::table::rename_ids(
        &mut payload,
        99,
        ("1", "2"),
        ("r", "s")
    ));
    assert!(!super::table::set_row_name(
        &mut payload,
        0,
        "missing",
        "New"
    ));
    assert!(!super::table::set_cell(
        &mut payload,
        0,
        "missing",
        "H",
        None
    ));
    assert!(!super::table::push_row(&mut payload, 99, json!({})));
    assert!(!super::table::remove_row(&mut payload, 0, "missing"));
    assert!(!super::table::set_row_order(&mut payload, 99, &["r"]));
    assert_eq!(payload, before);
}

mod admission;
