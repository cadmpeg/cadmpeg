// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query join` integration tests.

use predicates::prelude::{predicate, PredicateBooleanExt};
use tempfile::tempdir;

use crate::binary_support::{assert_refused, cadmpeg, success_json};
use crate::query_support::write;

const CHECK_REPORT: &str = r#"{
  "ir_version": "11",
  "command": "check",
  "status": "ok",
  "refusal": null
}"#;

const JOIN_DOC: &str = r#"{
  "ir_version": "11",
  "design": {
    "features": [
      {"id": "f1", "native_ref": "n1"},
      {"id": "f2", "native_ref": "missing"}
    ]
  },
  "native": {
    "rhino": {
      "unknowns": [
        {"id": "n1", "kind": "curve"},
        {"id": "n2", "kind": "other"}
      ]
    }
  }
}"#;

const RIGHT_DOC: &str = r#"{
  "ir_version": "11",
  "native": {
    "rhino": {
      "unknowns": [
        {"id": "other-id", "name": "n1"}
      ]
    }
  }
}"#;

#[test]
fn join_help_mentions_left_key() {
    cadmpeg()
        .args(["query", "join", "--help"])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("--left-key")
                .and(predicate::str::contains("--right-key"))
                .and(predicate::str::contains("--mode"))
                .and(predicate::str::contains("--right-file"))
                .and(predicate::str::contains("left.id,right.links")),
        );
}

#[test]
fn join_unknown_arena_teaches() {
    let dir = tempdir().unwrap();
    let doc = write(dir.path(), "doc.json", JOIN_DOC);
    assert_refused(
        &[
            "query",
            "join",
            doc.to_str().unwrap(),
            "model.bogus",
            "native.rhino.unknowns",
            "--left-key",
            "native_ref",
            "--right-key",
            "id",
        ],
        &["unknown arena model.bogus", "addressable arenas"],
    );
}

#[test]
fn join_rejects_report() {
    let dir = tempdir().unwrap();
    let report = write(dir.path(), "report.json", CHECK_REPORT);
    assert_refused(
        &[
            "query",
            "join",
            report.to_str().unwrap(),
            "design.features",
            "native.rhino.unknowns",
            "--left-key",
            "native_ref",
            "--right-key",
            "id",
        ],
        &["command report", "SOURCE` on the CAD file"],
    );
}

#[test]
fn join_json_envelope_matched_native_ref() {
    let dir = tempdir().unwrap();
    let doc = write(dir.path(), "doc.json", JOIN_DOC);
    let value = success_json(cadmpeg().args([
        "query",
        "join",
        "--json",
        doc.to_str().unwrap(),
        "design.features",
        "native.rhino.unknowns",
        "--left-key",
        "native_ref",
        "--right-key",
        "id",
    ]));
    assert_eq!(value["command"], "query");
    let rows = value["payload"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["key"], "n1");
    assert_eq!(rows[0]["left"]["id"], "f1");
    assert_eq!(rows[0]["right"]["id"], "n1");
    assert_eq!(rows[0]["left_arena"], "design.features");
    assert_eq!(rows[0]["right_arena"], "native.rhino.unknowns");
}

#[test]
fn join_unmatched_and_right_file() {
    let dir = tempdir().unwrap();
    let left = write(dir.path(), "left.json", JOIN_DOC);
    let right = write(dir.path(), "right.json", RIGHT_DOC);

    let value = success_json(cadmpeg().args([
        "query",
        "join",
        "--json",
        left.to_str().unwrap(),
        "design.features",
        "native.rhino.unknowns",
        "--left-key",
        "native_ref",
        "--right-key",
        "id",
        "--mode",
        "unmatched",
    ]));
    let rows = value["payload"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["left"]["id"], "f2");
    assert_eq!(rows[0]["right"], serde_json::Value::Null);

    let value = success_json(cadmpeg().args([
        "query",
        "join",
        "--json",
        left.to_str().unwrap(),
        "design.features",
        "native.rhino.unknowns",
        "--left-key",
        "native_ref",
        "--right-key",
        "name",
        "--right-file",
        right.to_str().unwrap(),
    ]));
    let rows = value["payload"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["key"], "n1");
    assert_eq!(rows[0]["left"]["id"], "f1");
    assert_eq!(rows[0]["right"]["id"], "other-id");
    assert_eq!(rows[0]["left_file"], left.to_str().unwrap());
    assert_eq!(rows[0]["right_file"], right.to_str().unwrap());
}

#[test]
fn join_requires_keys() {
    let dir = tempdir().unwrap();
    let doc = write(dir.path(), "doc.json", JOIN_DOC);
    cadmpeg()
        .args([
            "query",
            "join",
            doc.to_str().unwrap(),
            "design.features",
            "native.rhino.unknowns",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("left-key"));
}

#[test]
fn a_key_path_that_reaches_nothing_is_refused_in_either_arena() {
    let dir = tempdir().unwrap();
    let doc = write(dir.path(), "doc.json", JOIN_DOC);
    for (left_key, right_key, path) in [
        ("native_reff", "id", "\"native_reff\""),
        ("native_ref", "idd", "\"idd\""),
    ] {
        cadmpeg()
            .args([
                "query",
                "join",
                doc.to_str().unwrap(),
                "design.features",
                "native.rhino.unknowns",
                "--left-key",
                left_key,
                "--right-key",
                right_key,
                "--mode",
                "unmatched",
            ])
            .assert()
            .failure()
            .stderr(
                predicate::str::contains(format!("field path {path} reaches no value"))
                    .and(predicate::str::contains("observed fields: id")),
            );
    }
}

#[test]
fn numbers_of_one_value_join_and_a_text_joins_no_number() {
    let dir = tempdir().unwrap();
    let doc = write(
        dir.path(),
        "doc.json",
        r#"{
  "ir_version": "11",
  "native": {"rhino": {
    "left": [{"id": "l", "index": 1}],
    "right": [{"id": "real", "index": 1.0}, {"id": "text", "index": "1"}]
  }}
}"#,
    );
    let value = success_json(cadmpeg().args([
        "query",
        "join",
        "--json",
        doc.to_str().unwrap(),
        "native.rhino.left",
        "native.rhino.right",
        "--left-key",
        "index",
        "--right-key",
        "index",
    ]));
    let rows = value["payload"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["key"], "1");
    assert_eq!(rows[0]["right"]["id"], "real");
}
