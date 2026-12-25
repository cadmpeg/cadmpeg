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
