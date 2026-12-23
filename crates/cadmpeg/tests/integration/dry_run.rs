// SPDX-License-Identifier: Apache-2.0
//! `convert --dry-run` and `--report -` on convert and dump.

use std::fs;
use std::path::Path;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::examples::unit_cube;
use predicates::prelude::predicate;
use tempfile::{tempdir, TempDir};

use crate::binary_support::{assert_refused, cadmpeg, report_on_stdout, run_in};
use crate::support::{cube_fixture, fixture, invalid_cube};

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

/// A temporary directory that holds the unit cube as `input.cadir.json`.
fn cube_dir() -> TempDir {
    let dir = tempdir().expect("temporary directory");
    cube_fixture(dir.path(), "input.cadir.json");
    dir
}

#[test]
fn dry_run_refuses_an_existing_output_as_the_real_run_does() {
    let dir = cube_dir();
    let output = dir.path().join("out.cadir.json");
    fs::write(&output, b"kept").expect("pre-create the output");
    let asserted = run_in(
        dir.path(),
        &[
            "convert",
            "input.cadir.json",
            "-o",
            "out.cadir.json",
            "--dry-run",
            "--report",
            "-",
        ],
    )
    .code(2)
    .stderr(predicate::str::contains(
        "exists; pass --force to overwrite",
    ));
    let report = report_on_stdout(&asserted);
    assert_eq!(report["status"], "failed");
    assert_eq!(report["dry_run"], true);
    assert_eq!(fs::read(&output).expect("read the output"), b"kept");
}

#[test]
fn forced_dry_run_over_an_existing_output_reports_the_plan_and_writes_nothing() {
    let dir = cube_dir();
    let output = dir.path().join("out.cadir.json");
    fs::write(&output, b"kept").expect("pre-create the output");
    let asserted = run_in(
        dir.path(),
        &[
            "convert",
            "input.cadir.json",
            "-o",
            "out.cadir.json",
            "--force",
            "--dry-run",
            "--report",
            "-",
        ],
    )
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
    let dir = cube_dir();
    let asserted = run_in(
        dir.path(),
        &[
            "convert",
            "input.cadir.json",
            "--to",
            "cadir",
            "--dry-run",
            "--report",
            "-",
        ],
    )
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
    let dir = cube_dir();
    let asserted = run_in(
        dir.path(),
        &[
            "convert",
            "input.cadir.json",
            "--to",
            "cadir",
            "--report",
            "-",
        ],
    )
    .code(2)
    .stderr(predicate::str::contains("refusing --report -"));
    assert!(asserted.get_output().stdout.is_empty());
    assert_eq!(names(dir.path()), vec!["input.cadir.json".to_owned()]);
}

#[test]
fn report_dash_with_an_output_file_writes_the_artifact_and_the_report() {
    let dir = cube_dir();
    let asserted = run_in(
        dir.path(),
        &[
            "convert",
            "input.cadir.json",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ],
    )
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
    assert_refused(
        &["convert", "input.cadir.json", "--dry-run", "--json"],
        &["not an output selector"],
    );
}

#[test]
fn dry_run_reject_errors_emits_the_refusal_and_writes_nothing() {
    let dir = tempdir().expect("temporary directory");
    let invalid = invalid_cube();
    fixture(dir.path(), "input.cadir.json", &invalid);
    let asserted = run_in(
        dir.path(),
        &[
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
        ],
    )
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
    let asserted = run_in(
        dir.path(),
        &[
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
        ],
    )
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
fn dry_run_of_a_binary_format_without_an_output_path_is_refused_as_the_real_run_is() {
    let dir = cube_dir();
    let asserted = run_in(
        dir.path(),
        &[
            "convert",
            "input.cadir.json",
            "--to",
            "rhino",
            "--dry-run",
            "--report",
            "-",
        ],
    )
    .code(2)
    .stderr(predicate::str::contains("refusing to write binary"));
    let report = report_on_stdout(&asserted);
    assert_eq!(report["status"], "failed");
    assert_eq!(report["refusal"]["code"], "binary_stdout_rejected");
    assert_eq!(report["dry_run"], true);
    assert_eq!(names(dir.path()), vec!["input.cadir.json".to_owned()]);
}

#[test]
fn dump_report_dash_with_an_output_writes_cadir_and_prints_the_report() {
    let dir = cube_dir();
    let asserted = run_in(
        dir.path(),
        &[
            "dump",
            "input.cadir.json",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ],
    )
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
    let dir = cube_dir();
    let asserted = run_in(dir.path(), &["dump", "input.cadir.json", "--report", "-"])
        .code(2)
        .stderr(predicate::str::contains("refusing --report -"));
    assert!(asserted.get_output().stdout.is_empty());
    assert_eq!(names(dir.path()), vec!["input.cadir.json".to_owned()]);
}

#[test]
fn check_refuses_a_report_on_standard_output() {
    let dir = cube_dir();
    run_in(dir.path(), &["check", "input.cadir.json", "--report", "-"])
        .code(2)
        .stderr(predicate::str::contains("refusing --report -"));
}

#[test]
fn convert_dash_output_writes_standard_output_and_no_dash_file() {
    let dir = cube_dir();
    let dash = dir.path().join("-");
    fs::write(&dash, b"kept").expect("pre-create a file named -");
    let output = cadmpeg()
        .current_dir(dir.path())
        .args(["convert", "input.cadir.json", "-o", "-", "--to", "cadir"])
        .output()
        .expect("cadmpeg runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let written: cadmpeg_ir::CadIr =
        json::from_slice(&output.stdout).expect("CADIR on standard output");
    assert_eq!(
        written.geometry.faces.len(),
        unit_cube()
            .expect("unit cube fixture is admitted")
            .geometry
            .faces
            .len()
    );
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
    let asserted = run_in(
        dir.path(),
        &["check", "--fragment", "bundle.json", "--report", "-"],
    )
    .code(2)
    .stderr(predicate::str::contains("refusing --report -"));
    assert!(asserted.get_output().stdout.is_empty());
}

#[test]
fn dry_run_with_a_missing_output_directory_is_refused_and_leaves_the_directory_uncreated() {
    let dir = cube_dir();
    run_in(
        dir.path(),
        &[
            "convert",
            "input.cadir.json",
            "-o",
            "nonexistent_dir/out.cadir.json",
            "--dry-run",
            "--report",
            "report.json",
        ],
    )
    .code(2)
    .stderr(predicate::str::contains(
        "the directory nonexistent_dir of nonexistent_dir/out.cadir.json cannot be opened",
    ));
    assert!(!dir.path().join("nonexistent_dir").exists());
    let report: serde_json::Value =
        json::from_slice(&fs::read(dir.path().join("report.json")).expect("read the report"))
            .expect("the report is JSON");
    assert_eq!(report["status"], "failed");
    assert_eq!(report["dry_run"], true);
}

#[test]
fn dry_run_refuses_one_path_for_the_output_and_the_report() {
    let dir = cube_dir();
    run_in(
        dir.path(),
        &[
            "convert",
            "input.cadir.json",
            "-o",
            "same.cadir.json",
            "--report",
            "same.cadir.json",
            "--dry-run",
        ],
    )
    .code(2)
    .stderr(predicate::str::contains("resolve to the same path"));
    assert_eq!(names(dir.path()), vec!["input.cadir.json".to_owned()]);
}

#[test]
fn dry_run_refuses_the_input_as_the_output() {
    let dir = cube_dir();
    run_in(
        dir.path(),
        &[
            "convert",
            "input.cadir.json",
            "-o",
            "input.cadir.json",
            "--force",
            "--dry-run",
        ],
    )
    .code(2)
    .stderr(predicate::str::contains("refusing to overwrite input"));
}

/// A CADIR output of a decoded file has a decode sidecar beside it. The
/// dry-run plans it, and the real run names both files it wrote.
#[cfg(feature = "f3d")]
#[test]
fn dry_run_and_real_run_name_the_same_files() {
    let dir = tempdir().expect("temporary directory");
    let input = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/f3d/join_absorbs_new_body.f3d");
    let input = input.to_str().expect("corpus path is UTF-8");
    let planned = run_in(
        dir.path(),
        &[
            "convert",
            input,
            "-o",
            "out.cadir.json",
            "--dry-run",
            "--report",
            "-",
        ],
    )
    .success();
    let planned = report_on_stdout(&planned);
    assert_eq!(
        planned["planned_outputs"],
        cadmpeg_core::json!(["out.cadir.json", "out.cadir.fidelity.json"])
    );
    let written = run_in(
        dir.path(),
        &["convert", input, "-o", "out.cadir.json", "--report", "-"],
    )
    .success();
    let written = report_on_stdout(&written);
    let files = written["written_outputs"]
        .as_array()
        .expect("written_outputs");
    let paths = files
        .iter()
        .map(|file| file["path"].as_str().expect("path"))
        .collect::<Vec<_>>();
    assert_eq!(paths, ["out.cadir.json", "out.cadir.fidelity.json"]);
    assert_eq!(files[0]["kind"], "cad");
    assert_eq!(files[1]["kind"], "decode_sidecar");
    let bytes = fs::read(dir.path().join("out.cadir.json")).expect("read the output");
    let digest = cadmpeg_ir::hash::digest::Sha256Digest::digest(&bytes);
    assert_eq!(files[0]["sha256"], digest.to_string());
}

#[test]
fn refused_dry_run_report_records_dry_run() {
    let dir = tempdir().expect("temporary directory");
    let invalid = invalid_cube();
    fixture(dir.path(), "input.cadir.json", &invalid);
    let asserted = run_in(
        dir.path(),
        &[
            "convert",
            "input.cadir.json",
            "--to",
            "cadir",
            "--dry-run",
            "--reject-errors",
            "--report",
            "-",
        ],
    )
    .code(1);
    let report = report_on_stdout(&asserted);
    assert_eq!(report["status"], "refused");
    assert_eq!(report["dry_run"], true);
    assert_eq!(names(dir.path()), vec!["input.cadir.json".to_owned()]);
}

/// `asm_two.AD_ASM` holds two part definitions, so the `sldprt` writer
/// plans `-1` and `-2` files beside the root.
#[cfg(all(feature = "alibre", feature = "sldprt"))]
#[test]
fn dry_run_refuses_an_existing_secondary_output() {
    let dir = tempdir().expect("temporary directory");
    let input = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/alibre/asm_two.AD_ASM");
    let input = input.to_str().expect("corpus path is UTF-8");
    let planned = run_in(
        dir.path(),
        &[
            "convert",
            input,
            "-o",
            "two.sldprt",
            "--dry-run",
            "--report",
            "-",
        ],
    )
    .success();
    let planned = report_on_stdout(&planned);
    assert_eq!(
        planned["planned_outputs"],
        cadmpeg_core::json!(["two.sldprt", "two-1.sldprt", "two-2.sldprt"])
    );
    let secondary = dir.path().join("two-1.sldprt");
    fs::write(&secondary, b"kept").expect("pre-create the secondary output");
    run_in(
        dir.path(),
        &["convert", input, "-o", "two.sldprt", "--dry-run"],
    )
    .code(2)
    .stderr(predicate::str::contains(
        "two-1.sldprt exists; pass --force to overwrite",
    ));
    assert_eq!(fs::read(&secondary).expect("read the secondary"), b"kept");
}
