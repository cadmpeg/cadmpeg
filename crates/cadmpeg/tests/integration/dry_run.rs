// SPDX-License-Identifier: Apache-2.0
//! `convert --dry-run` and `--report -` on convert and dump.

use std::fs;
use std::path::Path;

use assert_cmd::Command;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::examples::unit_cube;
use predicates::prelude::predicate;
use tempfile::tempdir;

use crate::support::fixture;

fn names(dir: &Path) -> Vec<String> {
    let mut names = fs::read_dir(dir)
        .expect("read the temporary directory")
        .map(|entry| {
            entry
                .expect("directory entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn report_on_stdout(assert: &assert_cmd::assert::Assert) -> serde_json::Value {
    json::from_slice(&assert.get_output().stdout).expect("stdout is a JSON command report")
}

#[test]
fn dry_run_with_an_existing_output_reports_the_plan_and_writes_nothing() {
    let dir = tempdir().expect("temporary directory");
    fixture(
        dir.path(),
        "input.cadir.json",
        &unit_cube().expect("unit cube fixture is admitted"),
    );
    let output = dir.path().join("out.cadir.json");
    fs::write(&output, b"kept").expect("pre-create the output");
    let asserted = Command::cargo_bin("cadmpeg")
        .unwrap()
        .current_dir(dir.path())
        .args([
            "convert",
            "input.cadir.json",
            "-o",
            "out.cadir.json",
            "--dry-run",
            "--report",
            "-",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("dry-run:"));
    let report = report_on_stdout(&asserted);
    assert_eq!(report["command"], "convert");
    assert_eq!(report["status"], "ok");
    assert_eq!(report["dry_run"], true);
    assert_eq!(
        report["planned_outputs"],
        cadmpeg_core::json!(["out.cadir.json"])
    );
    assert!(report["export"].is_object(), "{report}");
    assert_eq!(fs::read(&output).expect("read the output"), b"kept");
    assert!(!cadmpeg_ir::decode_sidecar_path(&output)
        .expect("the output names a file")
        .exists());
    assert_eq!(
        names(dir.path()),
        vec!["input.cadir.json".to_owned(), "out.cadir.json".to_owned()]
    );
}

#[test]
fn dry_run_without_an_output_path_reports_to_stdout_and_creates_no_files() {
    let dir = tempdir().expect("temporary directory");
    fixture(
        dir.path(),
        "input.cadir.json",
        &unit_cube().expect("unit cube fixture is admitted"),
    );
    let asserted = Command::cargo_bin("cadmpeg")
        .unwrap()
        .current_dir(dir.path())
        .args([
            "convert",
            "input.cadir.json",
            "--to",
            "cadir",
            "--dry-run",
            "--report",
            "-",
        ])
        .assert()
        .success();
    let report = report_on_stdout(&asserted);
    assert_eq!(report["status"], "ok");
    assert_eq!(report["dry_run"], true);
    assert_eq!(report["planned_outputs"], cadmpeg_core::json!([]));
    assert!(report["export"].is_object(), "{report}");
    assert_eq!(names(dir.path()), vec!["input.cadir.json".to_owned()]);
}

#[test]
fn report_dash_without_an_output_path_or_dry_run_is_refused() {
    let dir = tempdir().expect("temporary directory");
    fixture(
        dir.path(),
        "input.cadir.json",
        &unit_cube().expect("unit cube fixture is admitted"),
    );
    let asserted = Command::cargo_bin("cadmpeg")
        .unwrap()
        .current_dir(dir.path())
        .args([
            "convert",
            "input.cadir.json",
            "--to",
            "cadir",
            "--report",
            "-",
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("refusing --report -"));
    assert!(asserted.get_output().stdout.is_empty());
    assert_eq!(names(dir.path()), vec!["input.cadir.json".to_owned()]);
}

#[test]
fn report_dash_with_an_output_file_writes_the_artifact_and_the_report() {
    let dir = tempdir().expect("temporary directory");
    fixture(
        dir.path(),
        "input.cadir.json",
        &unit_cube().expect("unit cube fixture is admitted"),
    );
    let asserted = Command::cargo_bin("cadmpeg")
        .unwrap()
        .current_dir(dir.path())
        .args([
            "convert",
            "input.cadir.json",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ])
        .assert()
        .success();
    let report = report_on_stdout(&asserted);
    assert_eq!(report["command"], "convert");
    assert_eq!(report["status"], "ok");
    assert!(report["dry_run"].is_null());
    assert!(report["export"].is_object(), "{report}");
    let output = fs::read(dir.path().join("out.cadir.json")).expect("read the CADIR output");
    assert!(output.starts_with(b"{"), "CADIR JSON was written");
}

#[test]
fn dry_run_still_rejects_the_json_selector() {
    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args(["convert", "input.cadir.json", "--dry-run", "--json"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("not an output selector"));
}

#[test]
fn dry_run_reject_errors_emits_the_refusal_and_writes_nothing() {
    let dir = tempdir().expect("temporary directory");
    let mut invalid = unit_cube().expect("unit cube fixture is admitted");
    invalid.geometry.faces[0].surface =
        cadmpeg_ir::ids::SurfaceId::mint("test:model:surface#missing")
            .expect("valid identity for an absent surface");
    fixture(dir.path(), "input.cadir.json", &invalid);
    let asserted = Command::cargo_bin("cadmpeg")
        .unwrap()
        .current_dir(dir.path())
        .args([
            "convert",
            "input.cadir.json",
            "-o",
            "out.cadir.json",
            "--to",
            "cadir",
            "--dry-run",
            "--reject-errors",
            "--report",
            "-",
        ])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("export:record.invalid"));
    let report = report_on_stdout(&asserted);
    assert_eq!(report["status"], "refused");
    assert_eq!(report["dry_run"], true);
    assert_eq!(report["refusal"]["code"], "strict_export_rejected");
    assert!(report["export"].is_object(), "{report}");
    assert!(!dir.path().join("out.cadir.json").exists());
    assert_eq!(names(dir.path()), vec!["input.cadir.json".to_owned()]);
}

#[cfg(feature = "step")]
#[test]
fn dry_run_reject_empty_on_an_empty_document_refuses_before_writing() {
    let dir = tempdir().expect("temporary directory");
    fixture(dir.path(), "input.cadir.json", &cadmpeg_ir::CadIr::empty());
    let asserted = Command::cargo_bin("cadmpeg")
        .unwrap()
        .current_dir(dir.path())
        .args([
            "convert",
            "input.cadir.json",
            "-o",
            "out.step",
            "--to",
            "step",
            "--dry-run",
            "--reject-empty",
            "--report",
            "-",
        ])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("export:output.empty"));
    let report = report_on_stdout(&asserted);
    assert_eq!(report["status"], "refused");
    assert_eq!(report["dry_run"], true);
    assert_eq!(report["refusal"]["code"], "strict_export_rejected");
    assert!(!dir.path().join("out.step").exists());
    assert_eq!(names(dir.path()), vec!["input.cadir.json".to_owned()]);
}

#[cfg(feature = "rhino")]
#[test]
fn dry_run_of_a_binary_format_without_an_output_path_is_admitted() {
    let dir = tempdir().expect("temporary directory");
    fixture(
        dir.path(),
        "input.cadir.json",
        &unit_cube().expect("unit cube fixture is admitted"),
    );
    let asserted = Command::cargo_bin("cadmpeg")
        .unwrap()
        .current_dir(dir.path())
        .args([
            "convert",
            "input.cadir.json",
            "--to",
            "rhino",
            "--dry-run",
            "--report",
            "-",
        ])
        .assert()
        .success();
    let stderr = String::from_utf8_lossy(&asserted.get_output().stderr);
    assert!(stderr.contains("dry-run:"), "{stderr}");
    assert!(!stderr.contains("refusing to write binary"), "{stderr}");
    let report = report_on_stdout(&asserted);
    assert_eq!(report["dry_run"], true);
    assert_eq!(report["planned_outputs"], cadmpeg_core::json!([]));
    assert_eq!(names(dir.path()), vec!["input.cadir.json".to_owned()]);
}

#[test]
fn dump_report_dash_with_an_output_writes_cadir_and_prints_the_report() {
    let dir = tempdir().expect("temporary directory");
    fixture(
        dir.path(),
        "input.cadir.json",
        &unit_cube().expect("unit cube fixture is admitted"),
    );
    let asserted = Command::cargo_bin("cadmpeg")
        .unwrap()
        .current_dir(dir.path())
        .args([
            "dump",
            "input.cadir.json",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ])
        .assert()
        .success();
    let report = report_on_stdout(&asserted);
    assert_eq!(report["command"], "dump");
    assert_eq!(report["status"], "ok");
    assert!(report["export"].is_object(), "{report}");
    let output = fs::read(dir.path().join("out.cadir.json")).expect("read the CADIR output");
    assert!(output.starts_with(b"{"), "CADIR JSON was written");
}

#[test]
fn dump_report_dash_without_an_output_is_refused() {
    let dir = tempdir().expect("temporary directory");
    fixture(
        dir.path(),
        "input.cadir.json",
        &unit_cube().expect("unit cube fixture is admitted"),
    );
    let asserted = Command::cargo_bin("cadmpeg")
        .unwrap()
        .current_dir(dir.path())
        .args(["dump", "input.cadir.json", "--report", "-"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("refusing --report -"));
    assert!(asserted.get_output().stdout.is_empty());
    assert_eq!(names(dir.path()), vec!["input.cadir.json".to_owned()]);
}

#[test]
fn check_refuses_a_report_on_standard_output() {
    let dir = tempdir().expect("temporary directory");
    fixture(
        dir.path(),
        "input.cadir.json",
        &unit_cube().expect("unit cube fixture is admitted"),
    );
    Command::cargo_bin("cadmpeg")
        .unwrap()
        .current_dir(dir.path())
        .args(["check", "input.cadir.json", "--report", "-"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("refusing --report -"));
}

#[test]
fn convert_dash_output_refuses_to_overwrite_an_existing_dash_file() {
    let dir = tempdir().expect("temporary directory");
    fixture(
        dir.path(),
        "input.cadir.json",
        &unit_cube().expect("unit cube fixture is admitted"),
    );
    let dash = dir.path().join("-");
    fs::write(&dash, b"kept").expect("pre-create the output named -");
    Command::cargo_bin("cadmpeg")
        .unwrap()
        .current_dir(dir.path())
        .args(["convert", "input.cadir.json", "-o", "-", "--to", "cadir"])
        .assert()
        .code(2)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("pass --force"));
    assert_eq!(fs::read(&dash).expect("read the dash file"), b"kept");
}

#[test]
fn fragment_check_refuses_a_report_on_standard_output() {
    let dir = tempdir().expect("temporary directory");
    let document = unit_cube().expect("unit cube fixture is admitted");
    let finding = cadmpeg_ir::report::check::Finding {
        check: cadmpeg_ir::report::check::Check::GeometricConsistency,
        rule: cadmpeg_ir::rule_name!("cadmpeg/test.synthetic-finding-requiring-additional-context"),
        severity: cadmpeg_ir::report::Severity::Error,
        message: "synthetic finding requiring additional context".into(),
        entity: None,
        related: Vec::new(),
    };
    let bundle = cadmpeg_ir::repro::Bundle::incomplete(
        &document,
        &finding,
        &cadmpeg_ir::repro::CutOptions::default(),
        "finding requires complete-document context",
    );
    fs::write(
        dir.path().join("bundle.json"),
        json::to_vec(&bundle).expect("serialize the bundle"),
    )
    .expect("write the bundle");
    let asserted = Command::cargo_bin("cadmpeg")
        .unwrap()
        .current_dir(dir.path())
        .args(["check", "--fragment", "bundle.json", "--report", "-"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("refusing --report -"));
    assert!(asserted.get_output().stdout.is_empty());
}

#[test]
fn dry_run_with_a_missing_output_directory_writes_the_report_and_leaves_the_directory_uncreated() {
    let dir = tempdir().expect("temporary directory");
    fixture(
        dir.path(),
        "input.cadir.json",
        &unit_cube().expect("unit cube fixture is admitted"),
    );
    Command::cargo_bin("cadmpeg")
        .unwrap()
        .current_dir(dir.path())
        .args([
            "convert",
            "input.cadir.json",
            "-o",
            "nonexistent_dir/out.cadir.json",
            "--dry-run",
            "--report",
            "report.json",
        ])
        .assert()
        .success();
    assert!(!dir.path().join("nonexistent_dir").exists());
    let report: serde_json::Value =
        json::from_slice(&fs::read(dir.path().join("report.json")).expect("read the report"))
            .expect("the report is JSON");
    assert_eq!(report["status"], "ok");
    assert_eq!(report["dry_run"], true);
}

#[test]
fn refused_dry_run_report_records_dry_run() {
    let dir = tempdir().expect("temporary directory");
    let mut invalid = unit_cube().expect("unit cube fixture is admitted");
    invalid.geometry.faces[0].surface =
        cadmpeg_ir::ids::SurfaceId::mint("test:model:surface#missing")
            .expect("valid identity for an absent surface");
    fixture(dir.path(), "input.cadir.json", &invalid);
    let asserted = Command::cargo_bin("cadmpeg")
        .unwrap()
        .current_dir(dir.path())
        .args([
            "convert",
            "input.cadir.json",
            "--to",
            "cadir",
            "--dry-run",
            "--reject-errors",
            "--report",
            "-",
        ])
        .assert()
        .code(1);
    let report = report_on_stdout(&asserted);
    assert_eq!(report["status"], "refused");
    assert_eq!(report["dry_run"], true);
    assert_eq!(names(dir.path()), vec!["input.cadir.json".to_owned()]);
}
