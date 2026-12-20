// SPDX-License-Identifier: Apache-2.0
//! `-` as standard input and standard output, and the paths that input
//! errors name.

#[cfg(feature = "step")]
use std::fs;

#[cfg(feature = "step")]
use cadmpeg_core::serde_erase::json;

use crate::binary_support::cadmpeg;
#[cfg(feature = "step")]
use crate::support::corpus;

#[cfg(feature = "step")]
fn stdout_json(output: &std::process::Output) -> serde_json::Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    json::from_slice(&output.stdout).expect("JSON on standard output")
}

#[cfg(feature = "step")]
#[test]
fn a_dash_input_reads_standard_input() {
    let path = corpus("alibre/box.stp");
    let bytes = fs::read(&path).expect("read the corpus file");

    let from_file = cadmpeg()
        .args(["check", "--json"])
        .arg(&path)
        .output()
        .expect("cadmpeg runs");
    let from_stdin = cadmpeg()
        .args(["check", "-", "--json"])
        .write_stdin(bytes.clone())
        .output()
        .expect("cadmpeg runs");
    let from_file = stdout_json(&from_file);
    let from_stdin = stdout_json(&from_stdin);
    assert_eq!(from_stdin["status"], "ok");
    assert_eq!(from_file["check_report"], from_stdin["check_report"]);

    let measured_file = cadmpeg()
        .args(["measure", "--json"])
        .arg(&path)
        .output()
        .expect("cadmpeg runs");
    let measured_stdin = cadmpeg()
        .args(["measure", "-", "--json"])
        .write_stdin(bytes.clone())
        .output()
        .expect("cadmpeg runs");
    assert_eq!(
        stdout_json(&measured_file)["measure"]["bodies"],
        stdout_json(&measured_stdin)["measure"]["bodies"]
    );

    let inspected = cadmpeg()
        .args(["inspect", "-"])
        .write_stdin(bytes.clone())
        .output()
        .expect("cadmpeg runs");
    assert!(
        inspected.status.success(),
        "{}",
        String::from_utf8_lossy(&inspected.stderr)
    );
    assert!(String::from_utf8_lossy(&inspected.stdout).starts_with("format: step"));

    let dumped = cadmpeg()
        .args(["dump", "-", "-o", "-"])
        .write_stdin(bytes)
        .output()
        .expect("cadmpeg runs");
    let document = stdout_json(&dumped);
    assert!(document["geometry"]["faces"]
        .as_array()
        .is_some_and(|faces| !faces.is_empty()));
}

#[cfg(all(feature = "step", feature = "xt"))]
#[test]
fn a_dash_output_refuses_a_binary_target() {
    let output = cadmpeg()
        .args(["convert", "-o", "-", "--to", "xt"])
        .arg(corpus("alibre/box.stp"))
        .output()
        .expect("cadmpeg runs");
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("refusing to write binary xt to standard output"),
        "{stderr}"
    );
}

#[cfg(feature = "step")]
#[test]
fn check_refuses_a_report_on_standard_output_and_names_json() {
    let output = cadmpeg()
        .args(["check", "--report", "-"])
        .arg(corpus("alibre/box.stp"))
        .output()
        .expect("cadmpeg runs");
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("refusing --report -"), "{stderr}");
    assert!(stderr.contains("pass --json"), "{stderr}");
    assert!(!stderr.contains("--dry-run"), "{stderr}");
}

#[cfg(feature = "step")]
#[test]
fn a_report_on_standard_output_is_not_announced_on_standard_error() {
    let output = cadmpeg()
        .args(["convert", "--to", "step", "--dry-run", "--report", "-"])
        .arg(corpus("alibre/box.stp"))
        .output()
        .expect("cadmpeg runs");
    let report = stdout_json(&output);
    assert_eq!(report["command"], "convert");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("wrote report"), "{stderr}");
}

#[test]
fn a_directory_input_names_its_path_once() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let output = cadmpeg()
        .arg("check")
        .arg(dir.path())
        .output()
        .expect("cadmpeg runs");
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    let name = dir.path().display().to_string();
    // Windows refuses to open a directory; other systems open it and refuse the read.
    let action = if cfg!(windows) { "opening" } else { "reading" };
    assert!(stderr.contains(&format!("{action} {name}")), "{stderr}");
    assert_eq!(stderr.matches("os error").count(), 1, "{stderr}");
}

#[test]
fn a_missing_repro_report_names_its_path_once() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let report = dir.path().join("missing-report.json");
    let output = cadmpeg()
        .args(["repro", "--finding", "0", "-o"])
        .arg(dir.path().join("bundle.json"))
        .arg("--report")
        .arg(&report)
        .output()
        .expect("cadmpeg runs");
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("missing-report.json"), "{stderr}");
    assert_eq!(stderr.matches("os error").count(), 1, "{stderr}");
}
