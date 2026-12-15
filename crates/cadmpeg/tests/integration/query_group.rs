// SPDX-License-Identifier: Apache-2.0
//! `query item --where` and `query group`.
//!
//! Mixed JSON values are built in the test. The cube document is a serialized
//! `CadIr`.

use std::path::{Path, PathBuf};

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::IR_VERSION;
use predicates::prelude::predicate;
use tempfile::tempdir;

use crate::binary_support::cadmpeg;
use crate::query_support::write;

fn with_version(mut document: serde_json::Value) -> String {
    document["ir_version"] = cadmpeg_core::json!(IR_VERSION);
    document.to_string()
}

fn float_number(value: f64) -> serde_json::Value {
    serde_json::Value::Number(serde_json::Number::from_f64(value).expect("finite"))
}

fn mixed_document() -> String {
    let mut two_float = cadmpeg_core::json!({"id": "nf", "bucket": null});
    two_float["bucket"] = float_number(2.0);
    let order = (0..10)
        .map(|index| {
            cadmpeg_core::json!({
                "id": format!("r{index}"),
                "kind": if index < 8 { "other" } else { "cylinder" }
            })
        })
        .collect::<Vec<_>>();
    with_version(cadmpeg_core::json!({
        "model": {
            "rows": [
                {"id": "p1", "bucket": "plane"},
                {"id": "p2", "bucket": "plane"},
                {"id": "gone"},
                {"id": "nil", "bucket": null},
                {"id": "flag", "bucket": true},
                {"id": "n", "bucket": 2},
                two_float,
                {"id": "text", "bucket": "2"},
                {"id": "arr", "bucket": [1]},
                {"id": "obj", "bucket": {"a": 1}},
                {"id": "tab", "bucket": "a\tb"}
            ],
            "order": order,
            "picked": [
                {"id": "f1", "kind": "cylinder"},
                {"id": "f2", "kind": "plane"}
            ],
            "empty": []
        }
    }))
}

fn write_mixed(dir: &Path) -> PathBuf {
    write(dir, "mixed.json", &mixed_document())
}

const GROUP_TSV: &str = "\
value\tkind\tcount
2\tnumber\t2
plane\tstring\t2
<missing>\tmissing\t1
null\tnull\t1
true\tboolean\t1
2\tstring\t1
a\\tb\tstring\t1
<array>\tarray\t1
<object>\tobject\t1
";

#[test]
fn item_where_runs_before_head_and_projects_matches() {
    let dir = tempdir().unwrap();
    let path = write_mixed(dir.path());
    let file = path.to_str().unwrap();

    let output = cadmpeg()
        .args([
            "query",
            "item",
            file,
            "model.order",
            "--where",
            "kind=cylinder",
            "--head",
            "2",
            "--json",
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
    assert_eq!(value["view"], "item");
    let ids: Vec<&str> = value["payload"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["r8", "r9"]);

    cadmpeg()
        .args([
            "query",
            "item",
            file,
            "model.order",
            "--where",
            "kind=cylinder",
            "--head",
            "2",
            "--fields",
            "id,kind",
        ])
        .assert()
        .success()
        .stdout("id\tkind\nr8\tcylinder\nr9\tcylinder\n");

    let matches = cadmpeg()
        .args([
            "query",
            "item",
            file,
            "model.order",
            "--where",
            "kind=cylinder",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(matches.status.success());
    let value: serde_json::Value = json::from_slice(&matches.stdout).unwrap();
    let ids: Vec<&str> = value["payload"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["r8", "r9"]);
}

#[test]
fn item_where_on_an_existing_id_names_the_record() {
    let dir = tempdir().unwrap();
    let path = write_mixed(dir.path());
    let file = path.to_str().unwrap();
    let output = cadmpeg()
        .args([
            "query",
            "item",
            file,
            "model.picked",
            "f1",
            "f2",
            "--where",
            "kind=plane",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stdout.contains("\"id\": \"f2\""), "{stdout}");
    assert!(!stdout.contains("\"id\": \"f1\""));
    assert!(
        stderr.contains("record f1 in model.picked does not match --where"),
        "{stderr}"
    );
    assert!(!stderr.contains("no record"));

    cadmpeg()
        .args([
            "query",
            "item",
            file,
            "model.picked",
            "gone",
            "--where",
            "kind=plane",
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("no record in model.picked"));
}

#[test]
fn item_where_rejects_a_bad_predicate_unknown_arena_and_non_cadir() {
    let dir = tempdir().unwrap();
    let path = write_mixed(dir.path());
    let file = path.to_str().unwrap();

    cadmpeg()
        .args(["query", "item", file, "model.rows", "--where", "kind"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("PATH=VALUE"));
    cadmpeg()
        .args(["query", "item", file, "model.rows", "--where", "a..b=1"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("empty segment"));

    cadmpeg()
        .args([
            "query",
            "item",
            file,
            "model.missing",
            "--where",
            "kind=plane",
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("unknown arena"));

    let report = write(
        dir.path(),
        "report.json",
        &with_version(cadmpeg_core::json!({
            "command": "check",
            "status": "ok",
            "refusal": null
        })),
    );
    cadmpeg()
        .args([
            "query",
            "item",
            report.to_str().unwrap(),
            "model.rows",
            "--where",
            "kind=plane",
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("command report"));
}

#[test]
fn group_tsv_json_where_and_summary_round_trip() {
    let dir = tempdir().unwrap();
    let path = write_mixed(dir.path());
    let file = path.to_str().unwrap();

    cadmpeg()
        .args(["query", "group", file, "model.rows", "--by", "bucket"])
        .assert()
        .success()
        .stdout(GROUP_TSV);

    cadmpeg()
        .args(["query", "group", file, "model.empty", "--by", "bucket"])
        .assert()
        .success()
        .stdout("value\tkind\tcount\n");

    let output = cadmpeg()
        .args([
            "query",
            "group",
            file,
            "model.rows",
            "--by",
            "bucket",
            "--json",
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
    assert_eq!(value["status"], "ok");
    assert_eq!(value["view"], "group");
    assert_eq!(value["payload"]["arena"], "model.rows");
    assert_eq!(value["payload"]["by"], "bucket");
    assert_eq!(value["payload"]["total_records"], 11);
    assert_eq!(value["payload"]["matched_records"], 11);
    assert_eq!(
        value["payload"]["groups"],
        cadmpeg_core::json!([
            {"value": 2, "kind": "number", "count": 2},
            {"value": "plane", "kind": "string", "count": 2},
            {"value": null, "kind": "missing", "count": 1},
            {"value": null, "kind": "null", "count": 1},
            {"value": true, "kind": "boolean", "count": 1},
            {"value": "2", "kind": "string", "count": 1},
            {"value": "a\tb", "kind": "string", "count": 1},
            {"value": null, "kind": "array", "count": 1},
            {"value": null, "kind": "object", "count": 1}
        ])
    );

    let filtered = cadmpeg()
        .args([
            "query",
            "group",
            file,
            "model.rows",
            "--by",
            "bucket",
            "--where",
            "bucket=plane",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(filtered.status.success());
    let filtered: serde_json::Value = json::from_slice(&filtered.stdout).unwrap();
    assert_eq!(filtered["payload"]["total_records"], 11);
    assert_eq!(filtered["payload"]["matched_records"], 2);
    assert_eq!(filtered["payload"]["groups"].as_array().unwrap().len(), 1);
    assert_eq!(filtered["payload"]["groups"][0]["value"], "plane");
    assert_eq!(filtered["payload"]["groups"][0]["count"], 2);

    cadmpeg()
        .args(["query", "summary", "-"])
        .write_stdin(output.stdout)
        .assert()
        .success()
        .stdout(predicate::str::contains("kind\tcommand report"));
}

#[test]
fn group_reads_stdin_and_rejects_bad_input() {
    let dir = tempdir().unwrap();
    let path = write_mixed(dir.path());
    let file = path.to_str().unwrap();

    cadmpeg()
        .args(["query", "group", "-", "model.rows", "--by", "bucket"])
        .write_stdin(mixed_document())
        .assert()
        .success()
        .stdout(GROUP_TSV);

    cadmpeg()
        .args(["query", "group", file, "model.rows", "--by", "a..b"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("empty segment"));
    cadmpeg()
        .args([
            "query",
            "group",
            file,
            "model.rows",
            "--by",
            "bucket",
            "--where",
            "=plane",
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("empty path"));
    cadmpeg()
        .args(["query", "group", file, "model.nope", "--by", "id"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("unknown arena"));

    let report = write(
        dir.path(),
        "report.json",
        &with_version(cadmpeg_core::json!({
            "command": "check",
            "status": "ok",
            "refusal": null
        })),
    );
    cadmpeg()
        .args([
            "query",
            "group",
            report.to_str().unwrap(),
            "model.rows",
            "--by",
            "id",
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("command report"));
}

#[test]
fn cube_where_skips_leading_forward_coedges_and_groups_sense() {
    let dir = tempdir().unwrap();
    let ir = unit_cube().expect("unit cube");
    let path = dir.path().join("cube.cadir.json");
    std::fs::write(&path, ir.to_canonical_json().expect("cadir")).unwrap();
    let file = path.to_str().unwrap();

    let first = cadmpeg()
        .args([
            "query",
            "item",
            file,
            "geometry.coedges",
            "--head",
            "1",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(first.status.success());
    let first: serde_json::Value = json::from_slice(&first.stdout).unwrap();
    assert_eq!(first["payload"][0]["id"], "synthetic:cube:coedge#back:0");
    assert_eq!(first["payload"][0]["sense"], "forward");

    let matched = cadmpeg()
        .args([
            "query",
            "item",
            file,
            "geometry.coedges",
            "--where",
            "sense=reversed",
            "--head",
            "2",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        matched.status.success(),
        "{}",
        String::from_utf8_lossy(&matched.stderr)
    );
    let matched: serde_json::Value = json::from_slice(&matched.stdout).unwrap();
    let ids: Vec<&str> = matched["payload"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "synthetic:cube:coedge#back:2",
            "synthetic:cube:coedge#back:3"
        ]
    );
    assert!(matched["payload"]
        .as_array()
        .unwrap()
        .iter()
        .all(|record| record["sense"] == "reversed"));

    cadmpeg()
        .args(["query", "group", file, "geometry.coedges", "--by", "sense"])
        .assert()
        .success()
        .stdout(
            "value\tkind\tcount\n\
             forward\tstring\t12\n\
             reversed\tstring\t12\n",
        );

    let grouped = cadmpeg()
        .args([
            "query",
            "group",
            file,
            "geometry.coedges",
            "--by",
            "sense",
            "--where",
            "sense=forward",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(grouped.status.success());
    let grouped: serde_json::Value = json::from_slice(&grouped.stdout).unwrap();
    assert_eq!(grouped["payload"]["total_records"], 24);
    assert_eq!(grouped["payload"]["matched_records"], 12);
    assert_eq!(grouped["payload"]["groups"][0]["value"], "forward");
    assert_eq!(grouped["payload"]["groups"][0]["count"], 12);
    assert_eq!(grouped["payload"]["groups"].as_array().unwrap().len(), 1);
}

#[cfg(feature = "step")]
#[test]
fn group_reads_a_native_step_file() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/alibre/box.stp");
    let file = path.to_str().unwrap();
    let counts = cadmpeg()
        .args(["query", "counts", "--json", file])
        .output()
        .unwrap();
    assert!(
        counts.status.success(),
        "{}",
        String::from_utf8_lossy(&counts.stderr)
    );
    let counts: serde_json::Value = json::from_slice(&counts.stdout).unwrap();
    let faces = counts["payload"]["geometry.faces"].as_u64().unwrap();
    assert!(faces > 0);

    let grouped = cadmpeg()
        .args([
            "query",
            "group",
            file,
            "geometry.faces",
            "--by",
            "sense",
            "--from",
            "step",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        grouped.status.success(),
        "{}",
        String::from_utf8_lossy(&grouped.stderr)
    );
    let grouped: serde_json::Value = json::from_slice(&grouped.stdout).unwrap();
    assert_eq!(grouped["view"], "group");
    assert_eq!(grouped["payload"]["arena"], "geometry.faces");
    assert_eq!(grouped["payload"]["by"], "sense");
    assert_eq!(grouped["payload"]["total_records"], faces);
    assert_eq!(grouped["payload"]["matched_records"], faces);
    let sum: u64 = grouped["payload"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["count"].as_u64().unwrap())
        .sum();
    assert_eq!(sum, faces);
    for group in grouped["payload"]["groups"].as_array().unwrap() {
        assert!(matches!(
            group["kind"].as_str(),
            Some("string" | "number" | "boolean" | "null" | "missing" | "array" | "object")
        ));
    }

    let filtered = cadmpeg()
        .args([
            "query",
            "item",
            file,
            "geometry.faces",
            "--where",
            "sense=not-a-sense",
            "--head",
            "5",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(filtered.status.success());
    let filtered: serde_json::Value = json::from_slice(&filtered.stdout).unwrap();
    assert_eq!(filtered["payload"].as_array().unwrap().len(), 0);
}

#[cfg(feature = "f3d")]
mod f3d_corpus {
    use std::path::PathBuf;
    use std::process::Output;

    use cadmpeg_core::serde_erase::json;

    use crate::binary_support::cadmpeg;

    /// Two sketches, two extrudes of a sketch region, and a combine; the
    /// solid has plane faces only.
    fn combine_join() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/f3d/combine_join_control.f3d")
    }

    fn query(args: &[&str]) -> Output {
        cadmpeg()
            .arg("query")
            .args(&args[..1])
            .arg(combine_join())
            .args(&args[1..])
            .output()
            .expect("run query")
    }

    fn stdout_lines(output: &Output) -> Vec<String> {
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn where_without_head_returns_every_match() {
        let faces = stdout_lines(&query(&["counts", "--json"]));
        let counts: serde_json::Value = json::from_slice(faces.join("\n").as_bytes()).unwrap();
        let surfaces = counts["payload"]["geometry.surfaces"].as_u64();
        let planes = stdout_lines(&query(&[
            "item",
            "geometry.surfaces",
            "--where",
            "geometry.value.kind=plane",
            "--fields",
            "id",
        ]));
        assert_eq!(planes[0], "id");
        assert_eq!(u64::try_from(planes.len() - 1).ok(), surfaces);
    }

    #[test]
    fn a_path_through_an_array_selects_and_groups() {
        let path = "definition.operation.value.profile.picks.value.target.kind";
        let rows = stdout_lines(&query(&[
            "item",
            "design.features",
            "--where",
            &format!("{path}=sketch_region"),
            "--fields",
            "name",
        ]));
        assert_eq!(rows, ["name", "Extrude1", "Extrude2"]);
        let groups = stdout_lines(&query(&["group", "design.features", "--by", path]));
        assert_eq!(groups[0], "value\tkind\tcount");
        assert!(
            groups.contains(&"sketch_region\tstring\t2".to_owned()),
            "{groups:?}"
        );
        assert!(
            groups.contains(&"<missing>\tmissing\t3".to_owned()),
            "{groups:?}"
        );
    }

    #[test]
    fn a_mistyped_path_exits_2_and_lists_the_fields() {
        for args in [
            vec![
                "item",
                "geometry.surfaces",
                "--where",
                "geometry.value.knd=plane",
            ],
            vec!["group", "geometry.surfaces", "--by", "geometry.value.knd"],
        ] {
            let output = query(&args);
            assert_eq!(output.status.code(), Some(2), "{args:?}");
            assert!(output.stdout.is_empty(), "{args:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("field path \"geometry.value.knd\" reaches no value"),
                "{stderr}"
            );
            assert!(stderr.contains("observed fields:"), "{stderr}");
            assert!(stderr.contains("kind"), "{stderr}");
        }
    }

    #[test]
    fn no_match_prints_the_header_and_a_note() {
        for args in [
            vec![
                "item",
                "geometry.surfaces",
                "--where",
                "geometry.value.kind=torus",
                "--fields",
                "id",
            ],
            vec![
                "group",
                "geometry.surfaces",
                "--by",
                "geometry.value.kind",
                "--where",
                "geometry.value.kind=torus",
            ],
        ] {
            let output = query(&args);
            let lines = stdout_lines(&output);
            assert_eq!(lines.len(), 1, "{args:?}: {lines:?}");
            assert_eq!(
                String::from_utf8_lossy(&output.stderr),
                "(no matching records)\n"
            );
        }
    }

    #[test]
    fn an_id_that_fails_where_prints_no_ok_envelope() {
        let first =
            stdout_lines(&query(&["item", "geometry.surfaces", "--fields", "id"]))[1].clone();
        let output = query(&[
            "item",
            "geometry.surfaces",
            &first,
            "--where",
            "geometry.value.kind=torus",
            "--json",
        ]);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("does not match --where"), "{stderr}");
    }
}
