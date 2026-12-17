// SPDX-License-Identifier: Apache-2.0
//! JSON discovery for formats, dialects, and compiled schemas.

use cadmpeg_core::serde_erase::json;
use std::process::Output;

use crate::binary_support::cadmpeg;

fn run(args: &[&str]) -> Output {
    cadmpeg().args(args).output().expect("cadmpeg runs")
}

fn success(args: &[&str]) -> Output {
    let output = run(args);
    assert!(
        output.status.success(),
        "{} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn value(output: &Output) -> serde_json::Value {
    json::from_slice(&output.stdout).expect("command JSON")
}

fn assert_summary_accepts(stdout: &[u8], command: &str) {
    let summary = cadmpeg()
        .args(["query", "summary", "-"])
        .write_stdin(stdout.to_owned())
        .output()
        .expect("query summary runs");
    assert!(
        summary.status.success(),
        "{}",
        String::from_utf8_lossy(&summary.stderr)
    );
    let text = String::from_utf8(summary.stdout).expect("summary text");
    assert!(text.contains("kind\tcommand report"), "{text}");
    assert!(text.contains(&format!("command\t{command}")), "{text}");
    assert!(text.contains("status\tok"), "{text}");
    assert!(text.contains("generator\tcadmpeg "), "{text}");
    assert!(!text.contains("refusal_code"), "{text}");
}

fn format_row<'a>(report: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
    report["formats"]
        .as_array()
        .expect("formats")
        .iter()
        .find(|row| row["format"] == id)
        .unwrap_or_else(|| panic!("missing {id}"))
}

#[test]
fn formats_json_report_distinguishes_compiled_and_declared() {
    let text = success(&["formats"]);
    let table = String::from_utf8(text.stdout).expect("formats table");
    assert!(
        table.starts_with("FORMAT     READ   WRITE  EDIT                EXTENSIONS\n"),
        "{table}"
    );
    assert!(
        table.contains("cadir      yes    yes    verified_history    cadir, json"),
        "{table}"
    );
    assert!(
        table.contains("`cadmpeg dialects [FORMAT]` lists the dialects of each format."),
        "{table}"
    );
    assert!(!table.contains("compiled_reader"), "{table}");

    let output = success(&["formats", "--json"]);
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report = value(&output);
    assert_eq!(report["command"], "formats");
    assert_eq!(report["status"], "ok");
    assert!(report["refusal"].is_null());
    assert_eq!(report["ir_version"], cadmpeg_ir::IR_VERSION);
    assert!(report["generator"]
        .as_str()
        .is_some_and(|generator| generator.starts_with("cadmpeg ")));
    assert_summary_accepts(&output.stdout, "formats");

    let formats = report["formats"].as_array().expect("formats");
    let split = formats
        .iter()
        .position(|row| row["compiled_reader"] == false)
        .expect("a declared format this binary does not compile");
    assert!(formats[..split]
        .iter()
        .all(|row| row["compiled_reader"] == true));
    assert!(formats[split..]
        .iter()
        .all(|row| row["compiled_reader"] == false && row["compiled_writer"] == false));

    for row in formats {
        let id = &row["format"];
        assert_eq!(
            row["compiled_writer"],
            !row["edit_support"].is_null(),
            "{id}"
        );
        assert!(
            row["edit_support"].is_null()
                || ["verified_history", "unverified_history", "evaluated_only"]
                    .contains(&row["edit_support"].as_str().unwrap_or_default()),
            "{id}"
        );
        if row["compiled_reader"] == false {
            assert_eq!(row["extensions"], cadmpeg_core::json!([]), "{id}");
            assert_eq!(row["write_targets"], cadmpeg_core::json!([]), "{id}");
            assert!(row["default_write_target"].is_null(), "{id}");
            assert!(row["declared_dialect_count"].as_u64() > Some(0), "{id}");
        }
    }

    let cadir = format_row(&report, "cadir");
    assert_eq!(cadir["compiled_writer"], true);
    assert_eq!(cadir["edit_support"], "verified_history");
    assert_eq!(cadir["declared_dialect_count"], 0);
    assert!(cadir["default_write_target"].is_null());
    assert_eq!(cadir["write_targets"], cadmpeg_core::json!([]));

    let acis = format_row(&report, "acis");
    assert_eq!(acis["compiled_reader"], false);
    assert_eq!(acis["compiled_writer"], false);
    assert!(acis["edit_support"].is_null());
    assert_eq!(acis["extensions"], cadmpeg_core::json!([]));
    assert!(acis["declared_dialect_count"].as_u64().unwrap_or(0) > 0);

    #[cfg(feature = "step")]
    {
        let step = format_row(&report, "step");
        assert_eq!(step["compiled_reader"], true);
        assert_eq!(step["compiled_writer"], true);
        assert_eq!(step["edit_support"], "evaluated_only");
        assert_eq!(step["default_write_target"], "step:ap214");
        let dialects = step["write_targets"].as_array().expect("step dialects");
        assert!(dialects.iter().any(|id| id == "step:ap214"));
        assert!(dialects.iter().all(|id| id != "step:unknown"));
        assert!(
            step["declared_dialect_count"].as_u64()
                > Some(u64::try_from(dialects.len()).expect("target count"))
        );
    }
}

#[test]
fn dialects_json_report_distinguishes_declared_and_compiled() {
    let output = success(&["dialects", "--json"]);
    let report = value(&output);
    assert_eq!(report["command"], "dialects");
    assert_eq!(report["status"], "ok");
    assert!(report["refusal"].is_null());
    assert_eq!(report["ir_version"], cadmpeg_ir::IR_VERSION);
    assert_summary_accepts(&output.stdout, "dialects");

    let acis = format_row(&report, "acis");
    assert_eq!(acis["compiled_reader"], false);
    assert_eq!(acis["compiled_writer"], false);
    assert!(acis["default_write_target"].is_null());
    assert_eq!(acis["write_targets"], cadmpeg_core::json!([]));
    let rows = acis["dialects"].as_array().expect("acis dialects");
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|row| {
        row["compiled_write_target"] == false
            && row["declared_read"]
                .as_str()
                .is_some_and(|text| !text.is_empty())
            && row["declared_write"]
                .as_str()
                .is_some_and(|text| !text.is_empty() && !text.contains("(target)"))
    }));

    let step_output = success(&["dialects", "step", "--json"]);
    let step_report = value(&step_output);
    assert_summary_accepts(&step_output.stdout, "dialects");
    let sections = step_report["formats"].as_array().expect("one section");
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0]["format"], "step");
    let step_rows = sections[0]["dialects"].as_array().expect("step dialects");
    let unknown = step_rows
        .iter()
        .find(|row| row["id"] == "step:unknown")
        .expect("step:unknown");
    assert_eq!(unknown["compiled_write_target"], false);
    assert!(unknown["declared_read"]
        .as_str()
        .is_some_and(|text| !text.is_empty()));
    assert!(unknown["declared_write"]
        .as_str()
        .is_some_and(|text| !text.contains("(target)")));

    #[cfg(feature = "step")]
    {
        assert_eq!(sections[0]["compiled_reader"], true);
        assert_eq!(sections[0]["compiled_writer"], true);
        assert_eq!(sections[0]["default_write_target"], "step:ap214");
        let targets = sections[0]["write_targets"].as_array().expect("targets");
        assert!(targets.iter().any(|id| id == "step:ap214"));
        let ap214 = step_rows
            .iter()
            .find(|row| row["id"] == "step:ap214")
            .expect("step:ap214");
        assert_eq!(ap214["compiled_write_target"], true);
    }
    #[cfg(not(feature = "step"))]
    {
        assert_eq!(sections[0]["compiled_reader"], false);
        assert_eq!(sections[0]["compiled_writer"], false);
        assert!(sections[0]["default_write_target"].is_null());
        assert_eq!(sections[0]["write_targets"], cadmpeg_core::json!([]));
        assert!(step_rows
            .iter()
            .all(|row| row["compiled_write_target"] == false));
    }

    let unknown_format = run(&["dialects", "nosuch", "--json"]);
    assert_eq!(unknown_format.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&unknown_format.stderr);
    assert!(stderr.contains("no format nosuch"), "{stderr}");
}

#[test]
fn query_schema_raw_emits_compiled_schemas() {
    let document = success(&["query", "schema", "--raw"]);
    let types = success(&["query", "schema", "types", "--raw"]);
    assert!(document.stderr.is_empty());
    assert_eq!(document.stdout, types.stdout);
    let text = String::from_utf8(document.stdout).expect("schema text");
    assert_eq!(text, cadmpeg_ir::CADIR_JSON_SCHEMA);
    assert!(text.ends_with('\n'));
    let parsed: serde_json::Value = json::from_slice(text.as_bytes()).expect("schema JSON");
    assert_eq!(parsed["title"], "CadIr");

    let sidecar = success(&["query", "schema", "sidecar", "--raw"]);
    let sidecar_text = String::from_utf8(sidecar.stdout).expect("sidecar schema");
    assert_eq!(sidecar_text, cadmpeg_ir::DECODE_SIDECAR_JSON_SCHEMA);
    assert!(sidecar_text.ends_with('\n'));
    json::from_slice::<serde_json::Value>(sidecar_text.as_bytes()).expect("sidecar JSON");
}

#[test]
fn query_schema_raw_refuses_json_arena_and_file() {
    let conflict = run(&["query", "schema", "--raw", "--json"]);
    assert_eq!(conflict.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&conflict.stderr);
    assert!(stderr.contains("cannot be used with"), "{stderr}");

    for split in [
        &["query", "schema", "--json", "sidecar", "--raw"][..],
        &["query", "schema", "--raw", "types", "--json"][..],
    ] {
        let output = run(split);
        assert_eq!(output.status.code(), Some(2), "{split:?}");
        assert!(output.stdout.is_empty(), "{split:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("cannot be used with"),
            "{split:?}: {stderr}"
        );
    }

    let arena = run(&["query", "schema", "types", "model.bodies", "--raw"]);
    assert_eq!(arena.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&arena.stderr);
    assert!(
        stderr.contains("CADIR_JSON_SCHEMA") && stderr.contains("arena filter"),
        "{stderr}"
    );

    let file = run(&["query", "schema", "file", "foo.json", "--raw"]);
    assert_eq!(file.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&file.stderr);
    assert!(
        stderr.contains("compiled schemas") && stderr.contains("not `file`"),
        "{stderr}"
    );
}

#[test]
fn dialects_table_pads_every_column() {
    let output = success(&["dialects", "acis"]);
    let table = String::from_utf8(output.stdout).expect("dialects table");
    let header = table
        .lines()
        .find(|line| line.trim_start().starts_with("DIALECT"))
        .expect("dialects header");
    let write = header.find("WRITE").expect("WRITE column");
    let title = header.find("TITLE").expect("TITLE column");
    let rows: Vec<&str> = table
        .lines()
        .skip_while(|line| !line.trim_start().starts_with("DIALECT"))
        .skip(1)
        .take_while(|line| !line.is_empty())
        .collect();
    assert!(!rows.is_empty(), "{table}");
    for row in rows {
        assert_eq!(&row[write - 1..write], " ", "{row}");
        assert_eq!(&row[title - 1..title], " ", "{row}");
        assert_ne!(&row[write..=write], " ", "{row}");
    }
}
