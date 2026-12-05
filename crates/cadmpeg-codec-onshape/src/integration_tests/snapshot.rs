// SPDX-License-Identifier: Apache-2.0
use crate::loss::OnshapeLossCode;
use crate::test_support::fixture;
use crate::test_support::review::{decode, members, wire};
use cadmpeg_core::json;
use serde_json::Value;

fn typed(value: Value) -> Value {
    match value {
        Value::Object(values) => {
            json!({"typeName":"Map", "value": values.into_iter().map(|(key, value)| json!({"key":typed(Value::String(key)), "value":typed(value)})).collect::<Vec<_>>()})
        }
        Value::Array(values) => {
            json!({"typeName":"Array", "value":values.into_iter().map(typed).collect::<Vec<_>>()})
        }
        value => json!({"typeName":"Value", "value":value}),
    }
}

#[test]
fn snapshot_without_final_rollback_preserves_design() {
    let legacy = fixture("hole");
    let snapshot = json!({"schemaVersion":1,"entityIds":[],"entities":[],"createdBy":{},"variables":{},"sketchPlanes":{}});
    let bytes = members(&legacy, |members| {
        members.insert(
            "partstudios/studio/featurescript.json".into(),
            serde_json::to_vec(&json!({"result":typed(snapshot)})).unwrap(),
        );
    });
    let before = wire(&decode(&legacy));
    let after = wire(&decode(&bytes));
    assert_eq!(before["design"], after["design"]);
}

#[test]
fn invalid_snapshot_falls_back_with_named_loss() {
    let legacy = fixture("hole");
    for snapshot in [
        Value::Null,
        json!({"schemaVersion":2,"entityIds":[],"entities":[],"createdBy":{},"variables":{},"sketchPlanes":{}}),
    ] {
        let bytes = members(&legacy, |members| {
            members.insert(
                "partstudios/studio/featurescript.json".into(),
                serde_json::to_vec(&json!({"result":typed(snapshot)})).unwrap(),
            );
        });
        let result = decode(&bytes);
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| OnshapeLossCode::SnapshotUnreadable.matches(loss)));
        assert_eq!(wire(&decode(&legacy))["design"], wire(&result)["design"]);
    }
}
