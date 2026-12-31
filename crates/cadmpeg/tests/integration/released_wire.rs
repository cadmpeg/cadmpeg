// SPDX-License-Identifier: Apache-2.0
//! Documents that release 0.7.19 wrote in CADIR version 11 (§3.6).

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::tempdir;

use crate::binary_support::{cadmpeg, read_json};
use crate::support::corpus;

fn released(dir: &Path) -> PathBuf {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/released_wire_11");
    let document = dir.join("PartRev.cadir.json");
    let sidecar = cadmpeg_ir::decode_sidecar_path(&document).unwrap();
    for path in [&document, &sidecar] {
        fs::copy(fixtures.join(path.file_name().unwrap()), path).unwrap();
    }
    document
}

fn run(command: &str, input: &Path, output: &Path) -> serde_json::Value {
    let report = output.with_extension("report.json");
    cadmpeg()
        .arg(command)
        .arg(input)
        .arg("-o")
        .arg(output)
        .arg("--report")
        .arg(&report)
        .assert()
        .success();
    read_json(report)
}

#[test]
fn a_released_document_is_read_without_a_loss_and_written_unchanged() {
    let dir = tempdir().unwrap();
    let document = released(dir.path());
    let written = dir.path().join("written.cadir.json");
    let report = run("dump", &document, &written);
    assert!(report["read_report"].is_null(), "{}", report["read_report"]);
    assert_eq!(
        fs::read(&written).unwrap(),
        fs::read(&document).unwrap(),
        "the canonical form of a released document changed inside version 11"
    );
}

#[test]
fn a_released_document_is_unedited_for_a_native_write() {
    let dir = tempdir().unwrap();
    let from_release = dir.path().join("released.FCStd");
    run("convert", &released(dir.path()), &from_release);
    let from_source = dir.path().join("source.FCStd");
    run(
        "convert",
        &corpus("freecad_fcstd/fixtures/PartRev.FCStd"),
        &from_source,
    );
    assert_eq!(
        fs::read(from_release).unwrap(),
        fs::read(from_source).unwrap()
    );
}
