// SPDX-License-Identifier: Apache-2.0
//! `convert --dry-run` and `--report -` on convert and dump.

use std::fs;
use std::path::Path;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::examples::unit_cube;
use predicates::prelude::predicate;
use tempfile::{tempdir, TempDir};

#[cfg(any(feature = "f3d", all(feature = "alibre", feature = "sldprt")))]
use crate::binary_support::report_on_stdout;
use crate::binary_support::{cadmpeg, run_in};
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

fn cube_dir() -> TempDir {
    let dir = tempdir().expect("temporary directory");
    cube_fixture(dir.path(), "input.cadir.json");
    dir
}

fn run_case(
    case: &str,
    dir: &Path,
    args: &str,
    code: i32,
    stderr_needle: Option<&str>,
) -> std::process::Output {
    let output = cadmpeg()
        .current_dir(dir)
        .args(args.split_whitespace())
        .output()
        .unwrap_or_else(|error| panic!("{case}: cadmpeg runs: {error}"));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(code), "{case}: stderr: {stderr}");
    if let Some(needle) = stderr_needle {
        assert!(
            stderr.contains(needle),
            "{case}: stderr missing {needle:?}: {stderr}"
        );
    }
    output
}

fn stdout_report(case: &str, output: &std::process::Output) -> serde_json::Value {
    json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{case}: report on stdout is JSON: {error}"))
}

#[test]
fn dry_run_and_report_dash_plans_and_outputs() {
    #[allow(clippy::type_complexity)]
    #[rustfmt::skip]
    let cases: [(&str, bool, &str, Option<&str>, &str, Option<&[&str]>, bool, &[&str]); 4] = [
        ("forced_dry_run_over_an_existing_output_reports_the_plan_and_writes_nothing", true, "convert input.cadir.json -o out.cadir.json --force --dry-run --report -", Some("dry-run:"), "convert", Some(&["out.cadir.json"]), false, &["input.cadir.json", "out.cadir.json"]),
        ("dry_run_without_an_output_path_reports_to_stdout_and_creates_no_files", false, "convert input.cadir.json --to cadir --dry-run --report -", None, "convert", Some(&[]), false, &["input.cadir.json"]),
        ("report_dash_with_an_output_file_writes_the_artifact_and_the_report", false, "convert input.cadir.json -o out.cadir.json --report -", None, "convert", None, true, &["input.cadir.json", "out.cadir.json"]),
        ("dump_report_dash_with_an_output_writes_cadir_and_prints_the_report", false, "dump input.cadir.json -o out.cadir.json --report -", None, "dump", None, true, &["input.cadir.json", "out.cadir.json"]),
    ];
    for (name, precreate, args, stderr_needle, command, planned, expect_cadir, files) in cases {
        let dir = cube_dir();
        let output_path = dir.path().join("out.cadir.json");
        if precreate {
            fs::write(&output_path, b"kept").unwrap_or_else(|e| panic!("{name}: pre-create: {e}"));
        }
        let output = run_case(name, dir.path(), args, 0, stderr_needle);
        let report = stdout_report(name, &output);
        assert_eq!(report["command"], command, "{name}");
        assert_eq!(report["status"], "ok", "{name}");
        assert!(report["export"].is_object(), "{name}: {report}");
        if let Some(planned) = planned {
            assert_eq!(report["dry_run"], true, "{name}");
            assert_eq!(
                report["planned_outputs"],
                cadmpeg_core::json!(planned),
                "{name}"
            );
        } else {
            assert!(report["dry_run"].is_null(), "{name}");
        }
        if precreate {
            assert_eq!(
                fs::read(&output_path).unwrap_or_else(|e| panic!("{name}: read: {e}")),
                b"kept",
                "{name}"
            );
            let sidecar = cadmpeg_ir::decode_sidecar_path(&output_path)
                .unwrap_or_else(|| panic!("{name}: the output names a file"));
            assert!(!sidecar.exists(), "{name}");
        }
        if expect_cadir {
            let written =
                fs::read(&output_path).unwrap_or_else(|e| panic!("{name}: read CADIR: {e}"));
            assert!(written.starts_with(b"{"), "{name}: CADIR JSON was written");
        }
        assert_eq!(
            names(dir.path()),
            files.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
            "{name}"
        );
    }
}

#[test]
fn dry_run_refusals_emit_report_and_write_nothing() {
    #[allow(clippy::type_complexity)]
    #[cfg_attr(not(any(feature = "step", feature = "rhino")), allow(unused_mut))]
    let mut cases: Vec<(&str, &str, bool, &str, i32, &str, &str, Option<&str>, bool, Option<&str>)> = vec![
        ("dry_run_refuses_an_existing_output_as_the_real_run_does", "cube", true, "convert input.cadir.json -o out.cadir.json --dry-run --report -", 2, "exists; pass --force to overwrite", "failed", None, false, None),
        ("dry_run_reject_errors_emits_the_refusal_and_writes_nothing", "invalid", false, "convert input.cadir.json -o out.cadir.json --to cadir --dry-run --reject-errors --report -", 1, "export:record.invalid", "refused", Some("strict_export_rejected"), true, Some("out.cadir.json")),
    ];
    #[cfg(feature = "step")]
    cases.push((
        "dry_run_reject_empty_on_an_empty_document_refuses_before_writing",
        "empty",
        false,
        "convert input.cadir.json -o out.step --to step --dry-run --reject-empty --report -",
        1,
        "export:output.empty",
        "refused",
        Some("strict_export_rejected"),
        true,
        Some("out.step"),
    ));
    #[cfg(feature = "rhino")]
    cases.push((
        "dry_run_of_a_binary_format_without_an_output_path_is_refused_as_the_real_run_is",
        "cube",
        false,
        "convert input.cadir.json --to rhino --dry-run --report -",
        2,
        "refusing to write binary",
        "failed",
        Some("binary_stdout_rejected"),
        false,
        None,
    ));
    for (name, kind, precreate, args, code, needle, status, refusal, expect_export, absent) in cases
    {
        let dir = tempdir().unwrap_or_else(|e| panic!("{name}: tempdir: {e}"));
        match kind {
            "cube" => {
                cube_fixture(dir.path(), "input.cadir.json");
            }
            "invalid" => {
                fixture(dir.path(), "input.cadir.json", &invalid_cube());
            }
            "empty" => {
                fixture(dir.path(), "input.cadir.json", &cadmpeg_ir::CadIr::empty());
            }
            other => panic!("{name}: unknown input kind {other}"),
        }
        let existing = dir.path().join("out.cadir.json");
        if precreate {
            fs::write(&existing, b"kept").unwrap_or_else(|e| panic!("{name}: pre-create: {e}"));
        }
        let output = run_case(name, dir.path(), args, code, Some(needle));
        let report = stdout_report(name, &output);
        assert_eq!(report["status"], status, "{name}");
        assert_eq!(report["dry_run"], true, "{name}");
        if let Some(refusal) = refusal {
            assert_eq!(report["refusal"]["code"], refusal, "{name}");
        }
        if expect_export {
            assert!(report["export"].is_object(), "{name}: {report}");
        }
        if let Some(absent) = absent {
            assert!(
                !dir.path().join(absent).exists(),
                "{name}: {absent} should not exist"
            );
        }
        if precreate {
            assert_eq!(
                fs::read(&existing).unwrap_or_else(|e| panic!("{name}: read: {e}")),
                b"kept",
                "{name}"
            );
        } else {
            assert_eq!(
                names(dir.path()),
                vec!["input.cadir.json".to_owned()],
                "{name}"
            );
        }
    }
}

#[test]
fn report_dash_and_dry_run_path_refusals() {
    #[rustfmt::skip]
    let cases = [
        ("report_dash_without_an_output_path_or_dry_run_is_refused", "convert input.cadir.json --to cadir --report -", "refusing --report -", true),
        ("dump_report_dash_without_an_output_is_refused", "dump input.cadir.json --report -", "refusing --report -", true),
        ("dry_run_refuses_one_path_for_the_output_and_the_report", "convert input.cadir.json -o same.cadir.json --report same.cadir.json --force --dry-run", "resolve to the same path", false),
    ];
    for (name, args, needle, empty_stdout) in cases {
        let dir = cube_dir();
        let output = run_case(name, dir.path(), args, 2, Some(needle));
        if empty_stdout {
            assert!(output.stdout.is_empty(), "{name}: expected empty stdout");
        }
        assert_eq!(
            names(dir.path()),
            vec!["input.cadir.json".to_owned()],
            "{name}"
        );
    }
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
