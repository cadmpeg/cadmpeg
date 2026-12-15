// SPDX-License-Identifier: Apache-2.0
//! Process tests for `cadmpeg inspect features`.
//!
//! Corpus files exercise the Fusion feature scan, its agreement with `query
//! features`, and the refusal of formats without a bounded scan. Synthetic
//! bytes exercise a missing file, an unrecognized file, an input cap, and a
//! scan that stops before it selects a reader.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::IR_VERSION;
use predicates::prelude::predicate;

use crate::binary_support::cadmpeg;

#[cfg(any(
    feature = "f3d",
    feature = "sldprt",
    feature = "inventor",
    feature = "step"
))]
fn corpus(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus")
        .join(relative)
}

fn write_bytes(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("temp directory");
    let path = dir.path().join(name);
    fs::write(&path, bytes).expect("temp file");
    (dir, path)
}

fn run(path: &Path, args: &[&str]) -> Output {
    let mut command = cadmpeg();
    command.args(["inspect", "features"]).arg(path).args(args);
    command.output().expect("run inspect features")
}

fn assert_refused(path: &Path, args: &[&str], message: &str) {
    let output = run(path, args);
    assert_eq!(
        output.status.code(),
        Some(2),
        "stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(message), "{stderr}");
}

#[cfg(feature = "f3d")]
fn scan_kinds(path: &Path, args: &[&str]) -> Vec<String> {
    let output = run(path, args);
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("utf-8");
    assert!(stdout.contains("\ncomplete: yes\n"), "{stdout}");
    let (_, table) = stdout
        .split_once("\nordinal\tkind\n")
        .expect("table header");
    table
        .lines()
        .enumerate()
        .map(|(index, line)| {
            let (ordinal, kind) = line.split_once('\t').expect("two columns");
            assert_eq!(ordinal, index.to_string());
            kind.to_owned()
        })
        .collect()
}

#[cfg(feature = "f3d")]
fn query_operations(path: &Path) -> Vec<String> {
    let output = cadmpeg()
        .args(["query", "features", "--json"])
        .arg(path)
        .output()
        .expect("run query features");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = json::from_slice(&output.stdout).expect("json");
    value["payload"]
        .as_array()
        .expect("feature rows")
        .iter()
        .map(|row| row["operation"].as_str().expect("operation").to_owned())
        .collect()
}

/// Each Fusion timeline entry is one `query features` row of the matching
/// operation family, in timeline order.
#[cfg(feature = "f3d")]
#[test]
fn f3d_scan_rows_agree_with_query_features() {
    let families = [
        ("Sketch", "sketch"),
        ("Extrude", "extrude"),
        ("Revolve", "revolve"),
        ("Combine", "combine"),
        ("Fillet", "fillet"),
        ("WorkAxis", "datum"),
        ("C-Pattern", "pattern"),
        ("R-Pattern", "pattern"),
    ];
    for file in [
        "f3d/combine_join_control.f3d",
        "f3d/extrude_sign_top_pos.f3d",
        "f3d/circular_compute_identical.f3d",
        "f3d/symmetric_pattern_body.f3d",
        "f3d/thin_extrude_outside.f3d",
    ] {
        let path = corpus(file);
        let scanned = scan_kinds(&path, &[]);
        let decoded = query_operations(&path);
        assert_eq!(
            scanned.len(),
            decoded.len(),
            "{file}: {scanned:?} {decoded:?}"
        );
        for (kind, operation) in scanned.iter().zip(&decoded) {
            let family = families
                .iter()
                .find(|(native, _)| native == kind)
                .map(|(_, family)| *family);
            assert_eq!(family, Some(operation.as_str()), "{file}: {kind}");
        }
    }
}

#[cfg(feature = "f3d")]
#[test]
fn f3d_scan_lists_text_and_json_under_both_limit_profiles() {
    let path = corpus("f3d/combine_join_control.f3d");
    let desktop = scan_kinds(&path, &[]);
    assert_eq!(
        desktop,
        ["Sketch", "Extrude", "Sketch", "Extrude", "Combine"]
    );
    assert_eq!(scan_kinds(&path, &["--limits", "service"]), desktop);
    let size = fs::metadata(&path).expect("size").len().to_string();
    assert_eq!(scan_kinds(&path, &["--max-input-bytes", &size]), desktop);

    let output = run(&path, &["--json"]);
    assert!(output.status.success());
    let value: serde_json::Value = json::from_slice(&output.stdout).expect("json");
    assert_eq!(value["ir_version"], IR_VERSION);
    assert_eq!(value["command"], "inspect");
    assert_eq!(value["status"], "ok");
    assert_eq!(value["subcommand"], "features");
    assert_eq!(value["scan"]["format"], "f3d");
    assert_eq!(value["scan"]["census"]["complete"], true);
    assert_eq!(value["scan"]["census"]["total"], 5);
    assert_eq!(
        value["scan"]["census"]["rows"][4],
        cadmpeg_core::json!({"ordinal": 4, "kind": "Combine"})
    );
}

#[cfg(feature = "f3d")]
#[test]
fn an_f3z_listing_reads_whole_at_its_own_size_cap() {
    let path = corpus("f3d/hidden_part_in_linked_design.f3z");
    let size = fs::metadata(&path).expect("size").len().to_string();
    let output = run(&path, &["--max-input-bytes", &size]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("stop: source_bytes"), "{stdout}");
}

#[cfg(feature = "sldprt")]
#[test]
fn solidworks_has_no_bounded_scan_and_names_query_features() {
    let path = corpus("sldprt/cut_blind_default.SLDPRT");
    assert_refused(
        &path,
        &[],
        "sldprt has no bounded feature scan (reader has no design scan); \
         run: cadmpeg query features",
    );
}

#[cfg(feature = "inventor")]
#[test]
fn inventor_has_no_bounded_scan_and_names_query_features() {
    let path = corpus("nist-pmi/inventor/INV_nist_ctc_01_asme1_2021.ipt");
    assert_refused(
        &path,
        &[],
        "inventor has no bounded feature scan (compound reader has no bounded feature scan); \
         run: cadmpeg query features",
    );
}

#[cfg(feature = "step")]
#[test]
fn step_file_has_no_feature_scan() {
    let path = corpus("alibre/box.stp");
    assert_refused(
        &path,
        &[],
        "step has no bounded feature scan (reader has no design scan); run: cadmpeg query features",
    );
}

#[cfg(feature = "f3d")]
#[test]
fn a_truncated_f3d_exits_2() {
    let bytes = fs::read(corpus("f3d/combine_join_control.f3d")).expect("corpus file");
    let (_dir, path) = write_bytes("truncated.f3d", &bytes[..bytes.len() / 2]);
    assert_refused(
        &path,
        &[],
        "the scan stopped before it selected a reader: truncated",
    );
}

#[test]
fn input_cap_refuses_one_byte_past_the_limit() {
    let (_dir, path) = write_bytes("source.bin", b"abcd");
    cadmpeg()
        .args([
            "inspect",
            "features",
            path.to_str().expect("path"),
            "--max-input-bytes",
            "3",
        ])
        .assert()
        .code(2)
        .stdout("")
        .stderr(predicate::str::contains("resource limit on InputBytes"));
}

#[test]
fn input_cap_json_emits_versioned_refusal_report() {
    let (_dir, path) = write_bytes("source.bin", b"abcd");
    let output = run(&path, &["--json", "--max-input-bytes", "3"]);
    assert_eq!(output.status.code(), Some(2));
    let value: serde_json::Value = json::from_slice(&output.stdout).expect("refusal json");
    assert_eq!(value["ir_version"], IR_VERSION);
    assert_eq!(value["command"], "inspect");
    assert_eq!(value["status"], "failed");
    assert_eq!(value["subcommand"], "features");
    assert_eq!(value["refusal"]["code"], "resource_limit");
    assert_eq!(
        value["refusal"]["resource"],
        cadmpeg_core::json!({
            "dimension": "input_bytes",
            "reason": "budget_exceeded",
            "limit": 3,
            "used": 3,
            "requested": 1,
            "operation": "complete input",
        })
    );
}

#[test]
fn inspect_bytes_does_not_expose_features() {
    let output = cadmpeg()
        .args(["inspect", "bytes", "--help"])
        .output()
        .expect("run inspect bytes --help");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("utf-8");
    assert!(
        !stdout.contains("features"),
        "format-aware features tool leaked into `inspect bytes`: {stdout}"
    );
}

#[test]
fn missing_file_exits_2() {
    let dir = tempfile::tempdir().expect("temp directory");
    let path = dir.path().join("absent");
    assert_refused(&path, &[], &format!("opening {}", path.display()));
}

#[test]
fn unrecognized_bytes_exit_2() {
    let (_dir, path) = write_bytes("source.bin", b"unrecognized source");
    assert_refused(&path, &[], "the file format was not recognized");
}

#[test]
fn cadir_object_names_query_features() {
    let (_dir, path) = write_bytes("source.json", b"{}");
    assert_refused(
        &path,
        &[],
        "cadir has no bounded feature scan (reader has no design scan); run: cadmpeg query features",
    );
}
