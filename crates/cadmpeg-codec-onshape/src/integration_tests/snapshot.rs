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

fn with_snapshot(bytes: &[u8], snapshot: Value) -> Vec<u8> {
    members(bytes, |members| {
        members.insert(
            "partstudios/studio/featurescript.json".into(),
            serde_json::to_vec(&json!({"result":typed(snapshot)})).unwrap(),
        );
    })
}

fn charged(result: &cadmpeg_ir::codec::DecodeResult, code: OnshapeLossCode) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| code.matches(loss))
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn feature_creations_names_the_created_by_map() {
    let legacy = fixture("hole");
    let snapshot = |creations: &[(&str, Value)]| {
        let mut snapshot = json!({"schemaVersion":1,"entityIds":[],"entities":[],"variables":{},"sketchPlanes":{}});
        for (key, value) in creations {
            snapshot[*key] = value.clone();
        }
        decode(&with_snapshot(&legacy, snapshot))
    };
    let created = snapshot(&[("createdBy", json!({}))]);
    for read in [
        snapshot(&[("featureCreations", json!({}))]),
        snapshot(&[("featureCreations", json!([])), ("createdBy", json!({}))]),
    ] {
        assert!(charged(&read, OnshapeLossCode::SnapshotUnreadable).is_empty());
        assert_eq!(wire(&created)["design"], wire(&read)["design"]);
    }
    for unread in [snapshot(&[]), snapshot(&[("featureCreations", json!([]))])] {
        assert!(!charged(&unread, OnshapeLossCode::SnapshotUnreadable).is_empty());
    }
}

#[test]
fn final_topology_for_an_absent_input_state_charges_each_feature_once() {
    let bundle = super::projection::face_sketch_bundle([0.0, 0.0, 1.0], true);
    let legacy = members(
        &crate::test_support::review::edit(&bundle, |_, value| {
            let Some(features) = value.get_mut("features").and_then(Value::as_array_mut) else {
                return;
            };
            if features.len() >= 3 {
                let mut later = features[1].clone();
                later["featureId"] = json!("later-extrude");
                features.push(later);
            }
        }),
        |members| {
            members.insert(
                "partstudios/studio/bodydetails/index.json".into(),
                b"[]".to_vec(),
            );
        },
    );
    let snapshot = json!({"schemaVersion":1,"entityIds":[],"createdBy":{},"variables":{},"sketchPlanes":{},
        "entities":[{"entityType":"BODY","ids":["body"]},
            {"entityType":"FACE","ids":["side"],"orientation":true,
             "surface":{"type":"PLANE","origin":{"x":0.01,"y":-0.02,"z":0.005},"normal":{"x":0.0,"y":0.0,"z":1.0}}}]});
    let result = decode(&with_snapshot(&legacy, snapshot));
    let assumed = charged(&result, OnshapeLossCode::SnapshotInputStateAssumed);
    assert!(!assumed.is_empty());
    assert!(assumed
        .iter()
        .all(|message| message.contains("read as the final snapshot topology")));
    let mut subjects: Vec<_> = assumed
        .iter()
        .map(|message| message.rsplit("subject: ").next().unwrap().to_owned())
        .collect();
    let count = subjects.len();
    subjects.sort();
    subjects.dedup();
    assert_eq!(subjects.len(), count);
    assert!(charged(&decode(&legacy), OnshapeLossCode::SnapshotInputStateAssumed).is_empty());
}

#[test]
fn unreadable_snapshot_topology_names_the_legacy_topology() {
    let legacy = fixture("hole");
    let snapshot = json!({"schemaVersion":1,"entityIds":[],"entities":[{"entityType":"MATE_CONNECTOR","ids":["connector"]}],"createdBy":{},"variables":{},"sketchPlanes":{}});
    let result = decode(&with_snapshot(&legacy, snapshot));
    assert!(charged(&result, OnshapeLossCode::SnapshotUnreadable)
        .iter()
        .any(|message| message.contains("used the legacy rollback responses for topology")));
    assert_eq!(wire(&decode(&legacy))["design"], wire(&result)["design"]);
}

fn with_sketch_attachment(bytes: &[u8]) -> Vec<u8> {
    members(bytes, |members| {
        members.insert(
            "partstudios/studio/sketches.json".into(),
            serde_json::to_vec(
                &json!({"sketches":[{"featureId":"side-sketch","sketchMatrix":[
                    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.005, 0.0, 0.0, 0.0, 1.0
                ]}]}),
            )
            .unwrap(),
        );
    })
}

fn unreadable_planes() -> [Value; 3] {
    [
        json!({"origin":{"x":0.0,"y":0.0,"z":0.005}}),
        json!({"origin":{"value":{"x":0.0,"y":0.0,"z":0.005}},"normal":{"value":{"x":0.0,"y":0.0,"z":1.0}},"x":{"value":{"x":1.0,"y":0.0,"z":0.0}}}),
        json!({"origin":{"x":0.0,"y":0.0},"normal":{"x":0.0,"y":0.0,"z":1.0},"x":{"x":1.0,"y":0.0,"z":0.0}}),
    ]
}

fn plane_snapshot(plane: &Value) -> Value {
    json!({"schemaVersion":1,"entityIds":[],"entities":[],"createdBy":{},"variables":{},"sketchPlanes":{"side-sketch":plane}})
}

#[test]
fn snapshot_sketch_plane_that_does_not_read_keeps_the_legacy_attachment() {
    let legacy = with_sketch_attachment(&super::projection::face_sketch_bundle(
        [0.0, 0.0, 1.0],
        true,
    ));
    let expected = wire(&decode(&legacy));
    for plane in unreadable_planes() {
        let result = decode(&with_snapshot(&legacy, plane_snapshot(&plane)));
        assert_eq!(
            expected["design"]["sketches"],
            wire(&result)["design"]["sketches"]
        );
        assert!(charged(&result, OnshapeLossCode::SnapshotUnreadable)
            .iter()
            .any(
                |message| message.contains("used the legacy sketch attachment")
                    && message.ends_with("subject: side-sketch")
            ));
    }
}

#[test]
fn snapshot_sketch_plane_that_does_not_read_without_legacy_plane_keeps_the_support_frame() {
    let bundle = super::projection::face_sketch_bundle([0.0, 0.0, 1.0], true);
    let expected = wire(&decode(&with_snapshot(
        &bundle,
        plane_snapshot(&Value::Null),
    )));
    for plane in &unreadable_planes()[..2] {
        let result = decode(&with_snapshot(&bundle, plane_snapshot(plane)));
        assert_eq!(
            expected["design"]["sketches"],
            wire(&result)["design"]["sketches"]
        );
        assert!(charged(&result, OnshapeLossCode::SnapshotUnreadable)
            .iter()
            .any(|message| message.contains("used the support face frame")
                && message.ends_with("subject: side-sketch")));
    }
}

#[test]
fn snapshot_sketch_plane_omitting_a_coordinate_without_legacy_plane_reads_it_as_zero() {
    let bundle = super::projection::face_sketch_bundle([0.0, 0.0, 1.0], true);
    let complete = json!({"origin":{"x":0.0,"y":0.0,"z":0.0},"normal":{"x":0.0,"y":0.0,"z":1.0},"x":{"x":1.0,"y":0.0,"z":0.0}});
    let expected = wire(&decode(&with_snapshot(&bundle, plane_snapshot(&complete))));
    let omitted = &unreadable_planes()[2];
    let result = decode(&with_snapshot(&bundle, plane_snapshot(omitted)));
    assert_eq!(
        expected["design"]["sketches"],
        wire(&result)["design"]["sketches"]
    );
    assert!(charged(&result, OnshapeLossCode::SnapshotUnreadable)
        .iter()
        .any(
            |message| message.contains("snapshot plane origin does not state three coordinates")
                && message.contains("read each omitted coordinate as 0")
                && message.ends_with("subject: side-sketch")
        ));
}
