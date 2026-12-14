// SPDX-License-Identifier: Apache-2.0
//! Native CAD input for the CADIR-accepting `cadmpeg query` views.

use std::process::Output;

use assert_cmd::assert::Assert;
use predicates::prelude::{predicate, PredicateBooleanExt};
use tempfile::TempDir;

use crate::binary_support::cadmpeg;
use crate::query_support::write;

fn cadir_text() -> String {
    let mut document = cadmpeg_core::json!({
        "geometry": {
            "points": [
                {"id": "point#1"},
                {"id": "point#2", "origin": "point#1"}
            ]
        },
        "model": {
            "product_definitions": [
                {"id": "product#1", "shape": "point#1"}
            ]
        }
    });
    document["ir_version"] = cadmpeg_core::json!(cadmpeg_ir::IR_VERSION);
    document.to_string()
}

fn output(args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>) -> Output {
    cadmpeg().args(args).output().unwrap()
}

fn success(args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>) -> Assert {
    cadmpeg().args(args).assert().success()
}

#[test]
fn cadir_json_accepts_every_cadir_view() {
    let directory = tempfile::tempdir().unwrap();
    let path = write(directory.path(), "document.json", &cadir_text());
    let file = path.to_str().unwrap();

    success(["query", "counts", file]).stdout(
        predicate::str::contains("geometry\tpoints\t2")
            .and(predicate::str::contains("model\tproduct_definitions\t1")),
    );
    success(["query", "summary", file]).stdout(predicate::str::contains("kind\tCADIR document"));
    success(["query", "item", file, "geometry.points", "point#1"])
        .stdout(predicate::str::contains("point#1"));
    success(["query", "group", file, "geometry.points", "--by", "id"]).stdout(
        "value\tkind\tcount\n\
         point#1\tstring\t1\n\
         point#2\tstring\t1\n",
    );
    success([
        "query",
        "graph",
        file,
        "geometry.points",
        "point#2",
        "--hops",
        "1",
    ])
    .stdout(predicate::str::contains("point#2").and(predicate::str::contains("point#1")));
    success([
        "query",
        "join",
        file,
        "geometry.points",
        "model.product_definitions",
        "--left-key",
        "id",
        "--right-key",
        "shape",
    ])
    .stdout(predicate::str::contains("point#1").and(predicate::str::contains("product#1")));
    success(["query", "schema", "file", file, "geometry.points"])
        .stdout(predicate::str::contains("path\tpresence"));
}

#[test]
fn whitespace_before_a_json_object_stays_an_artifact() {
    let directory = tempfile::tempdir().unwrap();
    let path = write(
        directory.path(),
        "document.json",
        &format!("\n\t{}", cadir_text()),
    );
    success(["query", "summary", path.to_str().unwrap()])
        .stdout(predicate::str::contains("kind\tCADIR document"));
}

#[test]
fn stdin_json_stays_an_artifact() {
    cadmpeg()
        .args(["query", "summary", "-"])
        .write_stdin(cadir_text())
        .assert()
        .success()
        .stdout(predicate::str::contains("kind\tCADIR document"));
}

#[test]
fn json_artifact_ignores_the_native_byte_cap() {
    let directory = tempfile::tempdir().unwrap();
    let path = write(directory.path(), "document.json", &cadir_text());
    success([
        "query",
        "summary",
        path.to_str().unwrap(),
        "--max-input-bytes",
        "1",
    ])
    .stdout(predicate::str::contains("kind\tCADIR document"));
}

#[test]
fn stdin_rejects_a_forced_input_format() {
    cadmpeg()
        .args(["query", "summary", "-", "--from", "cadir"])
        .write_stdin(cadir_text())
        .assert()
        .code(2)
        .stderr(predicate::str::contains(
            "`-` reads a JSON artifact from standard input",
        ));
}

#[test]
fn report_views_refuse_a_native_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("input.stp");
    std::fs::write(
        &path,
        "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n",
    )
    .unwrap();
    let file = path.to_str().unwrap();
    for (view, accepts) in [
        (
            "losses",
            "a command report or a .fidelity.json decode sidecar",
        ),
        (
            "findings",
            "a command report written by `check` or `convert`",
        ),
        ("fidelity", "a .fidelity.json decode sidecar"),
        ("lowering", "a convert or edit command report"),
    ] {
        let result = output(["query", view, file]);
        assert_eq!(result.status.code(), Some(2), "{view}");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains("is not a JSON artifact") && stderr.contains(accepts),
            "{view}: {stderr}"
        );
    }
}

#[cfg(feature = "step")]
fn step_point() -> String {
    "ISO-10303-21;\n\
     HEADER;\n\
     FILE_DESCRIPTION(('test'),'2;1');\n\
     FILE_NAME('test','2026-07-14T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');\n\
     FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\n\
     ENDSEC;\n\
     DATA;\n\
     #1=CARTESIAN_POINT('',(0.,0.,0.));\n\
     ENDSEC;\n\
     END-ISO-10303-21;\n"
        .to_owned()
}

#[cfg(feature = "step")]
fn write_step(directory: &std::path::Path, name: &str) -> std::path::PathBuf {
    write(directory, name, &step_point())
}

#[cfg(feature = "step")]
#[test]
fn native_step_file_accepts_every_cadir_view() {
    let directory = tempfile::tempdir().unwrap();
    let step = write_step(directory.path(), "input.stp");
    let forced = write_step(directory.path(), "input.dat");
    let file = step.to_str().unwrap();

    let native = output(["query", "counts", file]);
    assert!(
        native.status.success(),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    let native_counts = String::from_utf8(native.stdout).unwrap();
    assert!(
        native_counts.contains("model\tproduct_definitions\t1\n")
            && native_counts.contains("native.step\tunknowns\t1\n")
            && native_counts.contains("design\tnames\t0\n"),
        "{native_counts}"
    );

    let dumped = directory.path().join("decoded.cadir.json");
    success(["dump", file, "-o", dumped.to_str().unwrap()]);
    let json_counts = output(["query", "counts", dumped.to_str().unwrap()]);
    assert!(
        json_counts.status.success(),
        "{}",
        String::from_utf8_lossy(&json_counts.stderr)
    );
    assert_eq!(
        native_counts,
        String::from_utf8(json_counts.stdout).unwrap()
    );

    let forced_counts = output([
        "query",
        "counts",
        forced.to_str().unwrap(),
        "--from",
        "step",
    ]);
    assert!(
        forced_counts.status.success(),
        "{}",
        String::from_utf8_lossy(&forced_counts.stderr)
    );
    assert_eq!(
        native_counts,
        String::from_utf8(forced_counts.stdout).unwrap()
    );

    success(["query", "summary", file]).stdout(
        predicate::str::contains("kind\tCADIR document")
            .and(predicate::str::contains("decode_format\tstep"))
            .and(predicate::str::contains("decode_transfer\tdesign")),
    );
    success(["query", "item", file, "native.step.unknowns"])
        .stdout(predicate::str::contains("\"id\""));
    success(["query", "item", file, "model.product_definitions"]).success();
    success([
        "query",
        "graph",
        file,
        "model.product_definitions",
        "--hops",
        "0",
    ])
    .success();
    success([
        "query",
        "join",
        file,
        "model.product_definitions",
        "native.step.unknowns",
        "--left-key",
        "id",
        "--right-key",
        "id",
        "--right-file",
        file,
        "--mode",
        "all",
    ])
    .success();
    success(["query", "schema", "file", file, "native.step.unknowns"])
        .stdout(predicate::str::contains("path\tpresence"));

    let capped = output([
        "query",
        "counts",
        file,
        "--from",
        "step",
        "--max-input-bytes",
        "4",
    ]);
    assert_eq!(capped.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&capped.stderr).contains("during complete input"),
        "{}",
        String::from_utf8_lossy(&capped.stderr)
    );
}

#[cfg(feature = "solidcraft")]
#[test]
fn solidcraft_json_query_counts_and_summary_without_from() {
    let directory = tempfile::tempdir().unwrap();
    let path = write(
        directory.path(),
        "block.sc",
        r#"{"format":"solidcraft/57","name":"Block","units":"mm","params":[],"features":[]}"#,
    );
    let file = path.to_str().unwrap();
    let counts = output(["query", "counts", file]);
    assert!(
        counts.status.success(),
        "{}",
        String::from_utf8_lossy(&counts.stderr)
    );
    let text = String::from_utf8(counts.stdout).unwrap();
    assert!(
        text.starts_with("namespace\tarena\tentries\n") && text.contains("native.solidcraft\t"),
        "{text}"
    );
    success(["query", "summary", file]).stdout(
        predicate::str::contains("kind\tCADIR document")
            .and(predicate::str::contains("decode_format\tsolidcraft")),
    );
}

#[cfg(feature = "iges")]
fn iges_card(data: &str, section: char, sequence: u32) -> String {
    format!("{data:<72}{section}{sequence:>7}\n")
}

#[cfg(feature = "iges")]
#[test]
fn brace_prefixed_iges_query_counts_without_from() {
    let directory = tempfile::tempdir().unwrap();
    let text = format!(
        "{}{}{}",
        iges_card("{start", 'S', 1),
        iges_card("1H,,1H;,,;", 'G', 1),
        iges_card("S0000001G0000002D0000000P0000000", 'T', 1),
    );
    assert_eq!(text.as_bytes().first(), Some(&b'{'));
    let path = write(directory.path(), "brace.igs", &text);
    let counts = output(["query", "counts", path.to_str().unwrap()]);
    assert!(
        counts.status.success(),
        "{}",
        String::from_utf8_lossy(&counts.stderr)
    );
    let stdout = String::from_utf8(counts.stdout).unwrap();
    assert!(
        stdout.starts_with("namespace\tarena\tentries\n") && stdout.contains("native.iges\t"),
        "{stdout}"
    );
}

#[test]
fn report_json_still_summarizes() {
    let directory: TempDir = tempfile::tempdir().unwrap();
    let mut report = cadmpeg_core::json!({
        "command": "check",
        "status": "ok",
        "check_report": {"entity_counts": {}, "findings": []}
    });
    report["ir_version"] = cadmpeg_core::json!(cadmpeg_ir::IR_VERSION);
    let path = write(directory.path(), "report.json", &report.to_string());
    success(["query", "summary", path.to_str().unwrap()])
        .stdout(predicate::str::contains("kind\tcommand report"));
    success(["query", "findings", path.to_str().unwrap()]).success();
}
