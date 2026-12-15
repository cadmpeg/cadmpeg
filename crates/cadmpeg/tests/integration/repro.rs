// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg repro` fragment cutting and `--shrink`.

use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::check::Check;
use cadmpeg_registry::repro::Bundle;
use predicates::prelude::predicate;
use tempfile::tempdir;

fn write_report(dir: &Path, extra_points: usize) -> (PathBuf, PathBuf) {
    let input = dir.join("model.json");
    let report = dir.join("report.json");
    let mut document = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    document.geometry.points[0].set_position(Point3::new(50.0, 0.0, 0.0).try_into().unwrap());
    let mut extra_ids = Vec::with_capacity(extra_points);
    for index in 1..=extra_points {
        let mut point = document.geometry.points[0].clone();
        let id = format!("synthetic:extra:point#{index}");
        point.id = cadmpeg_ir::ids::PointId::mint(&id).expect("extra point id");
        let offset = f64::from(u32::try_from(index).expect("extra point index"));
        point.set_position(Point3::new(100.0 + offset, 0.0, 0.0).try_into().unwrap());
        extra_ids.push(id);
        document.geometry.points.push(point);
    }
    document.finalize();
    let mut finding = cadmpeg_ir::validate_neutral(&document)
        .expect("neutral validation")
        .findings
        .into_iter()
        .find(|finding| finding.check == Check::GeometricConsistency)
        .expect("geometric consistency finding");
    finding.related.extend(extra_ids);
    fs::write(&input, document.to_canonical_json().unwrap()).unwrap();
    let payload = cadmpeg_core::json!({
        "input_path": &input,
        "check_report": {"findings": [finding]}
    });
    fs::write(&report, json::to_vec(&payload).unwrap()).unwrap();
    (input, report)
}

fn manifest_rows(bundle: &serde_json::Value) -> u64 {
    bundle["metadata"]["manifest"]
        .as_array()
        .expect("manifest")
        .iter()
        .map(|entry| entry["rows"].as_u64().expect("row count"))
        .sum()
}

fn summary_field(text: &str, name: &str) -> String {
    text.lines()
        .find_map(|line| line.strip_prefix(&format!("{name}: ")).map(str::to_owned))
        .unwrap_or_else(|| panic!("missing {name} in {text}"))
}

fn reproduces(bytes: &[u8]) -> bool {
    let bundle: Bundle = json::from_slice(bytes).expect("bundle");
    cadmpeg_registry::repro::check(&bundle)
        .iter()
        .any(|finding| bundle.signature.reproduces(finding))
}

#[test]
fn repro_without_shrink_writes_the_cut_and_prints_nothing() {
    let dir = tempdir().unwrap();
    let (_input, report) = write_report(dir.path(), 0);
    let output = dir.path().join("bundle.json");
    let asserted = Command::cargo_bin("cadmpeg")
        .unwrap()
        .args([
            "repro",
            "--report",
            report.to_str().unwrap(),
            "--finding",
            "0",
            "-o",
            output.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::is_empty());
    assert!(asserted.get_output().stderr.is_empty());
    let bytes = fs::read(&output).unwrap();
    let bundle: Bundle = json::from_slice(&bytes).unwrap();
    assert!(bundle.document.fragment);
    assert_eq!(bundle.document.geometry.shells.len(), 1);
    assert_eq!(bundle.document.geometry.faces.len(), 6);
    assert_eq!(bundle.document.geometry.coedges.len(), 24);
    assert_eq!(bundle.document.geometry.edges.len(), 12);
    assert_eq!(bundle.document.geometry.vertices.len(), 8);
    assert_eq!(bundle.document.geometry.points.len(), 8);
    assert!(reproduces(&bytes));

    let before = bytes;
    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args([
            "repro",
            "--report",
            report.to_str().unwrap(),
            "--finding",
            "0",
            "-o",
            output.to_str().unwrap(),
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("pass --force to overwrite"));
    assert_eq!(fs::read(&output).unwrap(), before);

    let replaced = Command::cargo_bin("cadmpeg")
        .unwrap()
        .args([
            "repro",
            "--report",
            report.to_str().unwrap(),
            "--finding",
            "0",
            "-o",
            output.to_str().unwrap(),
            "--force",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        replaced.status.success(),
        "{}",
        String::from_utf8_lossy(&replaced.stderr)
    );
    let envelope: serde_json::Value = json::from_slice(&replaced.stdout).unwrap();
    assert_eq!(envelope["command"], "repro");
    assert_eq!(envelope["status"], "ok");
    assert_eq!(envelope["bundle"], output.to_str().unwrap());
    assert!(envelope["incomplete_reason"].is_null());
    assert!(envelope["shrink"].is_null());
    assert_eq!(fs::read(&output).unwrap(), before);
}

#[test]
fn repro_shrink_reduces_extra_rows_and_reports_sizes() {
    let dir = tempdir().unwrap();
    let (_input, report) = write_report(dir.path(), 32);
    let plain = dir.path().join("plain.json");
    let shrunk = dir.path().join("shrunk.json");
    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args([
            "repro",
            "--report",
            report.to_str().unwrap(),
            "--finding",
            "0",
            "-o",
            plain.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::is_empty());
    let plain_bytes = fs::read(&plain).unwrap();
    let plain_bundle: serde_json::Value = json::from_slice(&plain_bytes).unwrap();

    let output = Command::cargo_bin("cadmpeg")
        .unwrap()
        .args([
            "repro",
            "--report",
            report.to_str().unwrap(),
            "--finding",
            "0",
            "-o",
            shrunk.to_str().unwrap(),
            "--shrink",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    let shrunk_bytes = fs::read(&shrunk).unwrap();
    let shrunk_bundle: serde_json::Value = json::from_slice(&shrunk_bytes).unwrap();
    let original_records = manifest_rows(&plain_bundle);
    let shrunk_records = manifest_rows(&shrunk_bundle);
    assert!(shrunk_records < original_records);
    assert_eq!(
        summary_field(&text, "original_records")
            .parse::<u64>()
            .unwrap(),
        original_records
    );
    assert_eq!(
        summary_field(&text, "shrunk_records")
            .parse::<u64>()
            .unwrap(),
        shrunk_records
    );
    assert_eq!(
        summary_field(&text, "original_bytes")
            .parse::<u64>()
            .unwrap(),
        u64::try_from(plain_bytes.len()).unwrap()
    );
    assert_eq!(
        summary_field(&text, "shrunk_bytes").parse::<u64>().unwrap(),
        u64::try_from(shrunk_bytes.len()).unwrap()
    );
    assert_eq!(summary_field(&text, "reproduced"), "yes");
    assert_eq!(
        summary_field(&text, "finding_entity"),
        "synthetic:cube:edge#0"
    );
    assert!(
        summary_field(&text, "reproduced_entity").contains(":edge#"),
        "{text}"
    );
    assert!(
        summary_field(&text, "new_findings").parse::<u64>().is_ok(),
        "{text}"
    );
    assert_eq!(summary_field(&text, "budget_seconds"), "10");
    assert_eq!(summary_field(&text, "budget_exhausted"), "no");
    assert!(reproduces(&shrunk_bytes));
}

#[test]
fn repro_shrink_json_keeps_reproduction_when_the_budget_ends() {
    let dir = tempdir().unwrap();
    let (_input, report) = write_report(dir.path(), 0);
    let output = dir.path().join("bundle.json");
    let command = Command::cargo_bin("cadmpeg")
        .unwrap()
        .args([
            "repro",
            "--report",
            report.to_str().unwrap(),
            "--finding",
            "0",
            "-o",
            output.to_str().unwrap(),
            "--shrink",
            "--shrink-budget",
            "0.000000001",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        command.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&command.stderr)
    );
    let envelope: serde_json::Value = json::from_slice(&command.stdout).unwrap();
    assert_eq!(envelope["ir_version"], cadmpeg_ir::IR_VERSION);
    assert_eq!(envelope["command"], "repro");
    assert_eq!(envelope["status"], "ok");
    let summary = &envelope["shrink"];
    let bytes = fs::read(&output).unwrap();
    assert_eq!(summary["reproduced"], true);
    assert_eq!(summary["budget_seconds"].as_f64(), Some(1e-9));
    assert_eq!(summary["budget_exhausted"], true);
    assert_eq!(summary["new_findings"], cadmpeg_core::json!([]));
    assert_eq!(
        summary["shrunk_bytes"].as_u64(),
        Some(u64::try_from(bytes.len()).unwrap())
    );
    assert_eq!(summary["original_bytes"], summary["shrunk_bytes"]);
    assert_eq!(summary["original_records"], summary["shrunk_records"]);
    let bundle: serde_json::Value = json::from_slice(&bytes).unwrap();
    assert_eq!(
        summary["shrunk_records"].as_u64(),
        Some(manifest_rows(&bundle))
    );
    assert!(reproduces(&bytes));
}

#[test]
fn repro_shrink_budget_without_shrink_exits_2() {
    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args([
            "repro",
            "--report",
            "report.json",
            "--finding",
            "0",
            "-o",
            "bundle.json",
            "--shrink-budget",
            "10",
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("shrink"));
}

#[test]
fn repro_shrink_budget_rejects_invalid_values() {
    for budget in ["0", "-1", "foo", "inf", "nan"] {
        Command::cargo_bin("cadmpeg")
            .unwrap()
            .args([
                "repro",
                "--report",
                "report.json",
                "--finding",
                "0",
                "-o",
                "bundle.json",
                "--shrink",
                "--shrink-budget",
                budget,
            ])
            .assert()
            .code(2);
    }
}

#[test]
fn repro_shrink_help_states_the_signature_limit() {
    let output = Command::cargo_bin("cadmpeg")
        .unwrap()
        .args(["repro", "--help"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    assert!(help.contains("finding signature"));
    assert!(help.contains("time budget"));
    assert!(help.contains("not guaranteed to be minimal"));
    assert!(help.contains("does not make the fragment anonymous"));
    assert!(help.contains("10"));
}

/// An `sldprt` design keeps source role codes as `codec:code` generation
/// roles; the redacted fragment of each declared-measure finding must still
/// read as CADIR.
#[cfg(feature = "sldprt")]
#[test]
fn repro_cuts_the_declared_measure_findings_of_a_solidworks_design() {
    let dir = tempdir().unwrap();
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/nist-pmi/sldprt/nist_ftc_06_asme1_rd_sw1802.SLDPRT");
    let report = dir.path().join("report.json");
    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args(["check", source.to_str().unwrap(), "--report"])
        .arg(&report)
        .assert()
        .success();
    let value: serde_json::Value = json::from_slice(&fs::read(&report).unwrap()).unwrap();
    let findings: Vec<usize> = value["check_report"]["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .enumerate()
        .filter(|(_, finding)| {
            finding["rule"]
                .as_str()
                .is_some_and(|rule| rule.starts_with("measure/declared."))
        })
        .map(|(index, _)| index)
        .collect();
    assert_eq!(findings.len(), 2);
    for index in findings {
        let bundle = dir.path().join(format!("bundle{index}.json"));
        let output = Command::cargo_bin("cadmpeg")
            .unwrap()
            .args(["repro", "--report", report.to_str().unwrap(), "--finding"])
            .arg(index.to_string())
            .arg("-o")
            .arg(&bundle)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "finding {index}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bundle: Bundle = json::from_slice(&fs::read(&bundle).unwrap()).unwrap();
        assert!(bundle.document.fragment);
    }
}
