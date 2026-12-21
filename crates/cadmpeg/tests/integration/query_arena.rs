// SPDX-License-Identifier: Apache-2.0
//! `--arena`, `--all`, truncation notes, and bare-arena suggestion tests.

use predicates::prelude::predicate;
use tempfile::tempdir;

use crate::binary_support::cadmpeg;
use crate::query_support::write;

const ITEM_DOC: &str = r#"{
  "ir_version": "11",
  "design": {
    "sketch_entities": [
      {
        "id": "ns:sketch_entity#offset:1299062:skamp:2",
        "kind": "point",
        "meta": {"tag": "a", "note": "x\ty"},
        "links": [1, 2],
        "optional": "present"
      },
      {
        "id": "ns:sketch_entity#offset:1299062:skamp:3",
        "kind": "line",
        "meta": {"tag": "b"}
      },
      {
        "id": "other:face#802",
        "kind": "face",
        "meta": {"tag": "c"}
      },
      {
        "id": "other:coedge#802",
        "kind": "coedge",
        "meta": {"tag": "d"}
      }
    ]
  },
  "native": {
    "creo": {
      "curve_parameters": [
        {"id": "creo:curve#818", "type_byte": 8, "feature_id": 11372},
        {"id": "creo:curve#825", "type_byte": 1, "feature_id": 11831}
      ]
    }
  }
}"#;

const FIRST_SKETCH: &str = r#"{
  "id": "ns:sketch_entity#offset:1299062:skamp:2",
  "kind": "point",
  "links": [
    1,
    2
  ],
  "meta": {
    "note": "x\ty",
    "tag": "a"
  },
  "optional": "present"
}"#;

#[test]
fn item_arena_flag_all_and_truncation_note() {
    let dir = tempdir().unwrap();
    let doc = write(dir.path(), "doc.json", ITEM_DOC);
    let path = doc.to_str().unwrap();

    // Default head = 1 emits a stderr note when more records exist.
    let single = cadmpeg()
        .args(["query", "item", path, "--arena", "sketch_entities"])
        .output()
        .unwrap();
    assert!(
        single.status.success(),
        "{}",
        String::from_utf8_lossy(&single.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&single.stdout),
        format!("{FIRST_SKETCH}\n")
    );
    let stderr = String::from_utf8_lossy(&single.stderr);
    assert!(
        stderr.contains("showing 1 of 4 records in design.sketch_entities"),
        "{stderr}"
    );
    assert!(stderr.contains("--all"), "{stderr}");

    // --arena before FILE with IDs works.
    let reordered = cadmpeg()
        .args([
            "query",
            "item",
            "--arena",
            "sketch_entities",
            path,
            "#offset:1299062:skamp:2",
            "other:face#802",
        ])
        .output()
        .unwrap();
    assert!(
        reordered.status.success(),
        "{}",
        String::from_utf8_lossy(&reordered.stderr)
    );
    let stdout = String::from_utf8_lossy(&reordered.stdout);
    assert!(stdout.contains("skamp:2") && stdout.contains("face#802"));
    assert!(reordered.stderr.is_empty());

    // --arena with --head works and emits no default-head note.
    let headed = cadmpeg()
        .args([
            "query",
            "item",
            path,
            "--arena",
            "sketch_entities",
            "--head",
            "2",
        ])
        .output()
        .unwrap();
    assert!(headed.status.success());
    let stdout = String::from_utf8_lossy(&headed.stdout);
    assert!(stdout.contains("skamp:2") && stdout.contains("skamp:3"));
    assert!(!stdout.contains("face#802"));
    assert!(headed.stderr.is_empty());

    // --all prints every record and emits no truncation note.
    let all = cadmpeg()
        .args(["query", "item", path, "--arena", "sketch_entities", "--all"])
        .output()
        .unwrap();
    assert!(all.status.success());
    let stdout = String::from_utf8_lossy(&all.stdout);
    assert!(
        stdout.contains("skamp:2")
            && stdout.contains("skamp:3")
            && stdout.contains("face#802")
            && stdout.contains("coedge#802")
    );
    assert!(all.stderr.is_empty());

    // --all conflicts with --head and with resolved IDs.
    let all_head = cadmpeg()
        .args([
            "query",
            "item",
            path,
            "--arena",
            "sketch_entities",
            "--all",
            "--head",
            "2",
        ])
        .output()
        .unwrap();
    assert_eq!(all_head.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&all_head.stderr).contains("cannot be used with"));

    let all_id = cadmpeg()
        .args([
            "query",
            "item",
            path,
            "--arena",
            "sketch_entities",
            "face#802",
            "--all",
        ])
        .output()
        .unwrap();
    assert_eq!(all_id.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&all_id.stderr).contains("cannot be used with"));

    // Missing arena names ARENA and --arena.
    let missing = cadmpeg().args(["query", "item", path]).output().unwrap();
    assert_eq!(missing.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&missing.stderr);
    assert!(
        stderr.contains("ARENA") && stderr.contains("--arena"),
        "{stderr}"
    );

    // Unknown bare arena suggests close matches from the document.
    let suggest = cadmpeg()
        .args(["query", "item", path, "curve_parameters"])
        .output()
        .unwrap();
    assert_eq!(suggest.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&suggest.stderr);
    assert!(
        stderr.contains("did you mean: native.creo.curve_parameters?"),
        "{stderr}"
    );
}

#[test]
fn group_and_schema_file_accept_arena_flag() {
    let dir = tempdir().unwrap();
    let doc = write(dir.path(), "doc.json", ITEM_DOC);
    let path = doc.to_str().unwrap();

    cadmpeg()
        .args([
            "query",
            "group",
            path,
            "--arena",
            "sketch_entities",
            "--by",
            "kind",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("point\tstring\t1"));

    cadmpeg()
        .args([
            "query",
            "group",
            path,
            "sketch_entities",
            "--arena",
            "other",
            "--by",
            "kind",
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("cannot be used with"));

    cadmpeg()
        .args([
            "query",
            "schema",
            "file",
            path,
            "--arena",
            "native.creo.curve_parameters",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("feature_id\t2/2\tnumber"));

    // Bare unknown arena on schema file suggests close matches from the document.
    cadmpeg()
        .args(["query", "schema", "file", path, "curve_parameters"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains(
            "did you mean: native.creo.curve_parameters?",
        ));
}
