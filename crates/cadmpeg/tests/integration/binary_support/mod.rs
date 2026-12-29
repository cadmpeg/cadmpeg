// SPDX-License-Identifier: Apache-2.0
//! The `cadmpeg` binary under test, shared by the CLI-driving integration
//! test binaries in this directory.

use std::path::Path;

use assert_cmd::assert::Assert;
use assert_cmd::Command;
use cadmpeg_core::serde_erase::json;
use predicates::prelude::predicate;
use serde_json::Value;

pub(crate) fn cadmpeg() -> Command {
    Command::cargo_bin("cadmpeg").unwrap()
}

pub(crate) fn run_in(dir: &Path, args: &[&str]) -> Assert {
    cadmpeg().current_dir(dir).args(args).assert()
}

#[track_caller]
pub(crate) fn assert_refused(args: &[&str], needles: &[&str]) {
    let mut asserted = cadmpeg().args(args).assert().code(2);
    for &needle in needles {
        asserted = asserted.stderr(predicate::str::contains(needle));
    }
}

#[track_caller]
pub(crate) fn success_stdout(command: &mut Command) -> Vec<u8> {
    let output = command.output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[track_caller]
pub(crate) fn success_json(command: &mut Command) -> Value {
    json::from_slice(&success_stdout(command)).unwrap()
}

pub(crate) fn report_on_stdout(asserted: &Assert) -> Value {
    json::from_slice(&asserted.get_output().stdout).expect("stdout is a JSON command report")
}

#[track_caller]
pub(crate) fn read_json(path: impl AsRef<Path>) -> Value {
    json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[track_caller]
pub(crate) fn forced_overwrite(args: &[&str], out: &Path, refusal: &str) -> Vec<u8> {
    std::fs::write(out, b"precious").unwrap();
    assert_refused(args, &[refusal]);
    assert_eq!(std::fs::read(out).unwrap(), b"precious");
    cadmpeg().args(args).arg("--force").assert().success();
    std::fs::read(out).unwrap()
}

#[track_caller]
pub(crate) fn assert_inspect_envelope(value: &Value, tool: &str) {
    assert_eq!(value["command"], "inspect");
    assert_eq!(value["subcommand"], tool);
    assert!(value["generator"].as_str().unwrap().starts_with("cadmpeg "));
}

#[track_caller]
pub(crate) fn assert_inspect_input_limit(
    tool: &str,
    args: impl FnOnce(&str) -> Vec<String>,
) -> (Value, String) {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("input.bin");
    std::fs::write(&input, b"12345").unwrap();
    let extra = args(input.to_str().unwrap());
    let output = cadmpeg()
        .args(["inspect", tool])
        .args(&extra)
        .args(["--json", "--max-input-bytes", "4"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let value: Value = json::from_slice(&output.stdout).unwrap();
    assert_inspect_envelope(&value, tool);
    assert_eq!(value["status"], "failed");
    assert_eq!(value["refusal"]["code"], "resource_limit");
    assert_eq!(value["ir_version"], cadmpeg_ir::IR_VERSION);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    (value, stderr)
}

#[cfg(any(feature = "f3d", all(feature = "creo", feature = "step")))]
#[track_caller]
pub(crate) fn export_note_contains(report: &Value, needle: &str) -> bool {
    report["export"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|note| note.as_str().is_some_and(|note| note.contains(needle)))
}
