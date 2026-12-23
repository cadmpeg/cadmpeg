// SPDX-License-Identifier: Apache-2.0
//! The `cadmpeg` binary under test, shared by the CLI-driving integration
//! test binaries in this directory.

use std::path::Path;

use assert_cmd::assert::Assert;
use assert_cmd::Command;
use cadmpeg_core::serde_erase::json;
use predicates::prelude::predicate;
use serde_json::Value;

/// The built `cadmpeg` binary, ready to take arguments.
pub(crate) fn cadmpeg() -> Command {
    Command::cargo_bin("cadmpeg").unwrap()
}

/// Runs `cadmpeg ARGS` in `dir`.
pub(crate) fn run_in(dir: &Path, args: &[&str]) -> Assert {
    cadmpeg().current_dir(dir).args(args).assert()
}

/// Runs `cadmpeg ARGS`, which must exit 2 and state every one of `needles` on
/// standard error.
#[track_caller]
pub(crate) fn assert_refused(args: &[&str], needles: &[&str]) {
    let mut asserted = cadmpeg().args(args).assert().code(2);
    for &needle in needles {
        asserted = asserted.stderr(predicate::str::contains(needle));
    }
}

/// Runs `command`, which must exit 0, and returns its standard output.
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

/// [`success_stdout`] read as JSON.
#[track_caller]
pub(crate) fn success_json(command: &mut Command) -> Value {
    json::from_slice(&success_stdout(command)).unwrap()
}

/// The command report that a `--report -` run wrote to standard output.
pub(crate) fn report_on_stdout(asserted: &Assert) -> Value {
    json::from_slice(&asserted.get_output().stdout).expect("stdout is a JSON command report")
}

/// The JSON document in the file at `path`.
#[track_caller]
pub(crate) fn read_json(path: impl AsRef<Path>) -> Value {
    json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// Fills `out`, which `ARGS` writes. `ARGS` must then refuse to replace it and
/// state `refusal`; with `--force` it must succeed, and its bytes return.
#[track_caller]
pub(crate) fn forced_overwrite(args: &[&str], out: &Path, refusal: &str) -> Vec<u8> {
    std::fs::write(out, b"precious").unwrap();
    assert_refused(args, &[refusal]);
    assert_eq!(std::fs::read(out).unwrap(), b"precious");
    cadmpeg().args(args).arg("--force").assert().success();
    std::fs::read(out).unwrap()
}
