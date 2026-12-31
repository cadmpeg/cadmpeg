// SPDX-License-Identifier: Apache-2.0
//! Resource and codec failures retain the CLI stream and exit contract.

use cadmpeg_core::serde_erase::json;
use std::fs;

use cadmpeg_ir::CadIr;
use serde_json::Value;
use tempfile::tempdir;

use crate::binary_support::{assert_inspect_input_limit, cadmpeg, read_json, success_json};

fn assert_resource_report(value: &Value, command: &str) {
    assert_eq!(value["ir_version"], cadmpeg_ir::IR_VERSION);
    assert_eq!(value["command"], command);
    assert_eq!(value["status"], "failed");
    assert!(value["generator"].is_string());
    assert_eq!(value["refusal"]["stage"], "decode");
    assert_eq!(value["refusal"]["code"], "resource_limit");
    assert_eq!(
        value["refusal"]["resource"],
        cadmpeg_core::json!({
            "dimension": "input_bytes",
            "reason": "budget_exceeded",
            "limit": 4,
            "used": 4,
            "requested": 1,
            "operation": "complete input",
        })
    );
    assert!(value["refusal"]["message"]
        .as_str()
        .unwrap()
        .contains("complete input"));
    assert!(value["decode_report"].is_null());
    assert!(value["check_report"].is_null());
    assert!(value["export"].is_null());
}

#[test]
fn report_files_retain_resource_refusals_without_writing_artifacts() {
    let directory = tempdir().unwrap();
    let input = directory.path().join("input.cadir.json");
    fs::write(&input, b"12345").unwrap();
    let native_format = cadmpeg_registry::input_names()
        .unwrap()
        .into_iter()
        .find(|name| {
            matches!(
                cadmpeg_registry::forced_input(name).unwrap(),
                Some(cadmpeg_registry::ForcedInput::Codec(_))
            )
        });
    for command in ["check", "dump", "convert", "inspect", "diff"] {
        if command == "inspect" && native_format.is_none() {
            continue;
        }
        let report = directory.path().join(format!("{command}-report.json"));
        let artifact = directory
            .path()
            .join(format!("{command}-output.cadir.json"));
        let mut process = cadmpeg();
        process.args([command, input.to_str().unwrap()]);
        if command == "diff" {
            process.arg(&input).args(["--from-a", "cadir"]);
        } else {
            let format = if command == "inspect" {
                native_format.unwrap()
            } else {
                "cadir"
            };
            process.args(["--input-format", format]);
        }
        if matches!(command, "dump" | "convert") {
            process.args(["-o", artifact.to_str().unwrap()]);
        } else {
            process.arg("--json");
        }
        let output = process
            .args([
                "--max-input-bytes",
                "4",
                "--report",
                report.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{command}");
        let value: Value = read_json(&report);
        assert_resource_report(&value, command);
        if matches!(command, "dump" | "convert") {
            assert!(output.stdout.is_empty(), "{command}");
        } else {
            let stdout: Value = json::from_slice(&output.stdout).unwrap();
            assert_eq!(stdout, value, "{command}");
        }
        assert!(!artifact.exists(), "{command}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("during complete input"));
    }
}

#[test]
fn check_resource_report_works_without_json_stdout() {
    let directory = tempdir().unwrap();
    let input = directory.path().join("input.cadir.json");
    let report = directory.path().join("check-report.json");
    fs::write(&input, b"12345").unwrap();
    let output = cadmpeg()
        .args([
            "check",
            input.to_str().unwrap(),
            "--input-format",
            "cadir",
            "--max-input-bytes",
            "4",
            "--report",
            report.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let value: Value = read_json(report);
    assert_resource_report(&value, "check");
}

#[cfg(feature = "iges")]
#[test]
fn codec_failures_write_one_envelope_for_each_reporting_command() {
    let directory = tempdir().unwrap();
    let malformed = directory.path().join("malformed.igs");
    fs::write(&malformed, b"not an IGES file").unwrap();
    let valid = directory.path().join("valid.cadir.json");
    fs::write(&valid, CadIr::empty().to_canonical_json().unwrap()).unwrap();
    for command in ["check", "inspect", "dump", "convert", "diff"] {
        for right_fails in [false, true] {
            if right_fails && command != "diff" {
                continue;
            }
            let report = directory
                .path()
                .join(format!("{command}-{right_fails}-report.json"));
            let mut process = cadmpeg();
            process.arg(command);
            if command == "diff" {
                if right_fails {
                    process.args([
                        valid.to_str().unwrap(),
                        malformed.to_str().unwrap(),
                        "--from-b",
                        "iges",
                    ]);
                } else {
                    process.args([
                        malformed.to_str().unwrap(),
                        valid.to_str().unwrap(),
                        "--from-a",
                        "iges",
                    ]);
                }
            } else {
                process.args([malformed.to_str().unwrap(), "--input-format", "iges"]);
            }
            if command == "convert" {
                process.args(["--to", "cadir"]);
            }
            if !matches!(command, "dump" | "convert") {
                process.arg("--json");
            }
            let output = process
                .args(["--report", report.to_str().unwrap()])
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(2));
            let value: Value = read_json(report);
            assert_eq!(value["command"], command);
            assert_eq!(value["status"], "failed");
            assert_eq!(value["refusal"]["stage"], "decode");
            assert_eq!(value["refusal"]["code"], "decode_failed");
            assert!(value["refusal"]["message"]
                .as_str()
                .unwrap()
                .contains("IGES"));
            if matches!(command, "dump" | "convert") {
                assert!(output.stdout.is_empty());
            } else {
                let stdout: Value = json::from_slice(&output.stdout).unwrap();
                assert_eq!(stdout, value);
            }
        }
    }
}

#[cfg(feature = "rhino")]
#[test]
fn binary_stdout_guard_writes_the_requested_refusal_report() {
    let directory = tempdir().unwrap();
    let input = directory.path().join("input.cadir.json");
    fs::write(&input, CadIr::empty().to_canonical_json().unwrap()).unwrap();
    let report = directory.path().join("binary-stdout-report.json");
    let output = cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "--to",
            "rhino",
            "--report",
            report.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let value: Value = read_json(report);
    assert_eq!(value["status"], "failed");
    assert_eq!(value["refusal"]["code"], "binary_stdout_rejected");
    assert_eq!(value["refusal"]["stage"], "plan");
}

#[cfg(feature = "usd")]
#[test]
fn binary_usd_dialects_are_refused_on_stdout_and_usda_is_written() {
    let directory = tempdir().unwrap();
    let input = directory.path().join("input.cadir.json");
    fs::write(&input, CadIr::empty().to_canonical_json().unwrap()).unwrap();
    for target in ["usd:usdz", "usd:usdc-0.8.0", "usd:usdc"] {
        let report = directory
            .path()
            .join(format!("{}.report.json", target.replace(':', "-")));
        let output = cadmpeg()
            .args([
                "convert",
                input.to_str().unwrap(),
                "--to",
                target,
                "--report",
                report.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{target}");
        assert!(output.stdout.is_empty(), "{target}");
        let value: Value = read_json(report);
        assert_eq!(value["status"], "failed", "{target}");
        assert_eq!(
            value["refusal"]["code"], "binary_stdout_rejected",
            "{target}"
        );
        assert_eq!(value["refusal"]["stage"], "plan", "{target}");
    }

    let usda = cadmpeg()
        .args(["convert", input.to_str().unwrap(), "--to", "usd:usda"])
        .output()
        .unwrap();
    assert!(
        usda.status.success(),
        "{}",
        String::from_utf8_lossy(&usda.stderr)
    );
    assert!(usda.stdout.starts_with(b"#usda 1.0"));

    for (target, ext) in [("usd:usdz", "usdz"), ("usd:usdc-0.8.0", "usdc")] {
        let binary_input = directory.path().join(format!("inherited.{ext}"));
        let written = cadmpeg()
            .args([
                "convert",
                input.to_str().unwrap(),
                "--to",
                target,
                "-o",
                binary_input.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            written.status.success(),
            "{target}: {}",
            String::from_utf8_lossy(&written.stderr)
        );
        let report = directory
            .path()
            .join(format!("inherited-{ext}.report.json"));
        let output = cadmpeg()
            .args([
                "convert",
                binary_input.to_str().unwrap(),
                "--to",
                "usd",
                "--report",
                report.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "inherited {ext}");
        assert!(output.stdout.is_empty(), "inherited {ext}");
        let value: Value = read_json(report);
        assert_eq!(value["status"], "failed", "inherited {ext}");
        assert_eq!(
            value["refusal"]["code"], "binary_stdout_rejected",
            "inherited {ext}"
        );
        assert_eq!(value["refusal"]["stage"], "plan", "inherited {ext}");
    }
}

#[test]
fn an_unopenable_report_directory_is_refused_before_the_decode() {
    let directory = tempdir().unwrap();
    let input = directory.path().join("input.cadir.json");
    let report = directory
        .path()
        .join("missing-directory")
        .join("report.json");
    fs::write(&input, b"12345").unwrap();
    let output = cadmpeg()
        .args([
            "check",
            input.to_str().unwrap(),
            "--json",
            "--input-format",
            "cadir",
            "--max-input-bytes",
            "4",
            "--report",
            report.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(!report.exists());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("missing-directory"), "{stderr}");
    assert!(!stderr.contains("resource limit"), "{stderr}");
}

#[test]
fn diff_refusal_report_cannot_replace_either_input() {
    let directory = tempdir().unwrap();
    let left = directory.path().join("left.cadir.json");
    let right = directory.path().join("right.cadir.json");
    let text = CadIr::empty().to_canonical_json().unwrap();
    for path in [&left, &right] {
        fs::write(path, &text).unwrap();
    }
    for limit in ["4".to_owned(), text.len().to_string()] {
        for report in [&left, &right] {
            cadmpeg()
                .args([
                    "diff",
                    left.to_str().unwrap(),
                    right.to_str().unwrap(),
                    "--from-a",
                    "cadir",
                    "--from-b",
                    "cadir",
                    "--max-input-bytes",
                    &limit,
                    "--report",
                    report.to_str().unwrap(),
                    "--force",
                ])
                .assert()
                .code(2);
            assert_eq!(fs::read(report).unwrap(), text.as_bytes());
        }
    }
}

#[test]
fn input_byte_override_admits_the_exact_file_length() {
    let directory = tempdir().unwrap();
    let input = directory.path().join("input.cadir.json");
    let text = CadIr::empty().to_canonical_json().unwrap();
    fs::write(&input, &text).unwrap();
    let value = success_json(cadmpeg().args([
        "check",
        input.to_str().unwrap(),
        "--json",
        "--limits",
        "service",
        "--max-input-bytes",
        &text.len().to_string(),
    ]));
    assert_eq!(value["status"], "ok");
    assert!(value["refusal"].is_null());
}

#[cfg(all(feature = "rhino", feature = "step"))]
#[test]
fn check_json_retains_semantic_decode_refusals() {
    let directory = tempdir().unwrap();
    let strict =
        crate::support::rhino_archive_with_unreadable_point(directory.path(), "unreadable.3dm");
    let unsupported = directory.path().join("part28.xml");
    fs::write(&unsupported, b"<iso_10303_28/>").unwrap();
    for (input, format, code) in [
        (&strict, "rhino", "strict_decode_rejected"),
        (&unsupported, "step", "unsupported_dialect"),
    ] {
        let report = directory.path().join(format!("{code}-report.json"));
        let output = cadmpeg()
            .args([
                "check",
                input.to_str().unwrap(),
                "--input-format",
                format,
                "--no-salvage",
                "--json",
                "--report",
                report.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let value: Value = json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["status"], "refused");
        assert_eq!(value["refusal"]["stage"], "decode");
        assert_eq!(value["refusal"]["code"], code);
        let saved: Value = read_json(report);
        assert_eq!(saved, value);
    }
}

#[test]
fn inspect_container_json_retains_resource_evidence() {
    let (value, stderr) = assert_inspect_input_limit("container", |file| vec![file.to_owned()]);
    assert_eq!(
        value["refusal"]["resource"],
        cadmpeg_core::json!({
            "dimension": "input_bytes", "reason": "budget_exceeded", "limit": 4,
            "used": 4, "requested": 1, "operation": "complete input",
        })
    );
    assert!(stderr.contains("during complete input"), "{stderr}");
}
