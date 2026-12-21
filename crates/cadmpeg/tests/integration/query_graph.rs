// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query graph` integration tests.

use cadmpeg_core::serde_erase::json;
use predicates::prelude::{predicate, PredicateBooleanExt};
use tempfile::tempdir;

use crate::binary_support::cadmpeg;
use crate::query_support::write;

const CHECK_REPORT: &str = r#"{
  "ir_version": "12",
  "command": "check",
  "status": "ok",
  "refusal": null
}"#;

const SIDECAR: &str = r#"{
  "ir_version": "12",
  "ir_sha256": "abc123"
}"#;

const BREP_DOC: &str = r#"{
  "ir_version": "12",
  "geometry": {
    "bodies": [{"id": "body#1"}],
    "regions": [{"id": "region#1", "body": "body#1", "shells": ["shell#1"]}],
    "shells": [{"id": "shell#1", "region": "region#1", "members": []}],
    "faces": [{"id": "face#1", "shell": "shell#1"}, {"id": "face#2", "shell": "shell#1"}]
  }
}"#;

const GRAPH_DOC: &str = r#"{
  "ir_version": "12",
  "design": {
    "features": [
      {
        "id": "f1",
        "links": ["n1"],
        "native_ref": "n2",
        "definition": {"parameters": {"segment_0_object": "n1"}}
      }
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

#[test]
fn graph_input_over_256_mib_is_refused_before_json_parse() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("oversized.json");
    let mut file = std::fs::File::create(&path).unwrap();
    std::io::Write::write_all(&mut file, b"{").unwrap();
    file.set_len(256 * 1024 * 1024 + 1).unwrap();
    cadmpeg()
        .args(["query", "graph", path.to_str().unwrap(), "geometry.faces"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains(
            "exceeds the query input limit of 256 MiB",
        ));
}

#[test]
fn graph_help_mentions_hops_follow_and_reverse() {
    cadmpeg()
        .args(["query", "graph", "--help"])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("--hops")
                .and(predicate::str::contains("--follow"))
                .and(predicate::str::contains("--reverse"))
                .and(predicate::str::contains("--max-paths"))
                .and(predicate::str::contains("start,path,record.id")),
        );
}

#[test]
fn graph_unknown_arena_teaches() {
    let dir = tempdir().unwrap();
    let doc = write(dir.path(), "doc.json", GRAPH_DOC);
    let missing = cadmpeg()
        .args(["query", "graph", doc.to_str().unwrap(), "model.bogus", "f1"])
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&missing.stderr);
    assert!(stderr.contains("unknown arena model.bogus"), "{stderr}");
    assert!(stderr.contains("addressable arenas"), "{stderr}");
    assert!(stderr.contains("query counts"), "{stderr}");
}

#[test]
fn graph_rejects_report_and_sidecar() {
    let dir = tempdir().unwrap();
    let report = write(dir.path(), "report.json", CHECK_REPORT);
    cadmpeg()
        .args([
            "query",
            "graph",
            report.to_str().unwrap(),
            "geometry.faces",
            "f1",
        ])
        .assert()
        .code(2)
        .stderr(
            predicate::str::contains("command report")
                .and(predicate::str::contains("query findings"))
                .and(predicate::str::contains("SOURCE` on the CAD file")),
        );

    let sidecar = write(dir.path(), "model.fidelity.json", SIDECAR);
    cadmpeg()
        .args([
            "query",
            "graph",
            sidecar.to_str().unwrap(),
            "geometry.faces",
            "f1",
        ])
        .assert()
        .code(2)
        .stderr(
            predicate::str::contains("fidelity.json")
                .and(predicate::str::contains("SOURCE` on the CAD file")),
        );
}

#[test]
fn graph_json_envelope() {
    let dir = tempdir().unwrap();
    let doc = write(dir.path(), "doc.json", GRAPH_DOC);
    let output = cadmpeg()
        .args([
            "query",
            "graph",
            "--json",
            doc.to_str().unwrap(),
            "design.features",
            "f1",
            "--hops",
            "1",
            "--follow",
            "links",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["command"], "query");
    let graph = value["payload"].as_array().unwrap();
    assert_eq!(graph.len(), 2);
    assert_eq!(graph[0]["start"], "design.features#f1");
    assert!(graph[0]["path"].as_array().unwrap().is_empty());
    assert_eq!(graph[1]["record"]["id"], "n1");
    assert_eq!(graph[1]["path"][0]["field"], "links");
}

#[test]
fn graph_brep_hops_3_reaches_faces() {
    let dir = tempdir().unwrap();
    let doc = write(dir.path(), "brep.json", BREP_DOC);
    let output = cadmpeg()
        .args([
            "query",
            "graph",
            "--json",
            doc.to_str().unwrap(),
            "geometry.bodies",
            "body#1",
            "--hops",
            "3",
            "--reverse",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = json::from_slice(&output.stdout).unwrap();
    let ids: Vec<&str> = value["payload"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["record"]["id"].as_str())
        .collect();
    assert!(ids.contains(&"body#1"), "{ids:?}");
    assert!(ids.contains(&"region#1"), "{ids:?}");
    assert!(ids.contains(&"shell#1"), "{ids:?}");
    assert!(ids.contains(&"face#1"), "{ids:?}");
    assert!(ids.contains(&"face#2"), "{ids:?}");
}

#[test]
fn graph_missing_id_teaches() {
    let dir = tempdir().unwrap();
    let doc = write(dir.path(), "doc.json", GRAPH_DOC);
    let missing = cadmpeg()
        .args([
            "query",
            "graph",
            doc.to_str().unwrap(),
            "design.features",
            "nope",
        ])
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&missing.stderr);
    assert!(stderr.contains("no record in design.features"), "{stderr}");
    assert!(stderr.contains("f1"), "{stderr}");

    let ambiguous = cadmpeg()
        .args(["query", "graph", doc.to_str().unwrap(), "features", "nope"])
        .output()
        .unwrap();
    assert_eq!(ambiguous.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&ambiguous.stderr);
    assert!(
        stderr.contains("ambiguous")
            && stderr.contains("design.features")
            && stderr.contains("process.features"),
        "{stderr}"
    );
}

#[test]
fn graph_partial_failure_json_emits_no_ok_envelope() {
    let dir = tempdir().unwrap();
    let doc = write(dir.path(), "doc.json", GRAPH_DOC);
    let output = cadmpeg()
        .args([
            "query",
            "graph",
            "--json",
            doc.to_str().unwrap(),
            "--arena",
            "design.features",
            "f1",
            "missing",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(
        output.stdout.is_empty(),
        "unexpected stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("missing"), "{stderr}");
}

#[test]
fn graph_arena_flag_and_default_head_note() {
    let dir = tempdir().unwrap();
    let doc = write(dir.path(), "brep.json", BREP_DOC);
    let output = cadmpeg()
        .args([
            "query",
            "graph",
            doc.to_str().unwrap(),
            "--arena",
            "faces",
            "--hops",
            "0",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("face#1"));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("starting from 1 of 2 records in geometry.faces"),
        "{stderr}"
    );

    let reordered = cadmpeg()
        .args([
            "query",
            "graph",
            "--arena",
            "faces",
            doc.to_str().unwrap(),
            "face#2",
            "--hops",
            "0",
        ])
        .output()
        .unwrap();
    assert!(
        reordered.status.success(),
        "{}",
        String::from_utf8_lossy(&reordered.stderr)
    );
    assert!(String::from_utf8_lossy(&reordered.stdout).contains("face#2"));
    assert!(reordered.stderr.is_empty());

    let missing_arena = cadmpeg()
        .args(["query", "graph", doc.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(missing_arena.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&missing_arena.stderr);
    assert!(
        stderr.contains("ARENA") && stderr.contains("--arena"),
        "{stderr}"
    );

    let conflict = cadmpeg()
        .args([
            "query",
            "graph",
            doc.to_str().unwrap(),
            "--arena",
            "faces",
            "face#1",
            "--head",
            "2",
        ])
        .output()
        .unwrap();
    assert_eq!(conflict.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&conflict.stderr);
    assert!(stderr.contains("cannot be used with"), "{stderr}");
}
