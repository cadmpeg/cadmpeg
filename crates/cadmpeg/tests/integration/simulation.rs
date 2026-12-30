// SPDX-License-Identifier: Apache-2.0
//! `convert --simulation`.

use tempfile::tempdir;

use crate::binary_support::cadmpeg;
use crate::support::corpus;

/// An assembly of a grounded base and an arm on a hinge, both of steel.
const ASSEMBLY: &str = "f3d/joint_revolute_angle_offset_limits.f3d";

/// Two parts of no stated material.
const UNSTATED: &str = "alibre/asm_two.AD_ASM";

fn convert(flags: &[&str], expected: i32) -> String {
    write(ASSEMBLY, "out.usda", flags, expected)
}

fn write(source: &str, name: &str, flags: &[&str], expected: i32) -> String {
    let dir = tempdir().expect("temporary directory");
    let written = dir.path().join(name);
    let output = cadmpeg()
        .arg("convert")
        .arg(corpus(source))
        .args(flags)
        .arg("-o")
        .arg(&written)
        .output()
        .expect("cadmpeg runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(expected), "{stderr}");
    std::fs::read_to_string(&written).unwrap_or_default()
}

#[test]
fn the_physical_records_are_written_with_the_flag_alone() {
    let schemas = [
        "PhysicsArticulationRootAPI",
        "float physics:mass = ",
        "PhysicsMeshCollisionAPI",
        "def PhysicsFixedJoint",
        "def PhysicsScene",
    ];
    let plain = convert(&[], 0);
    let simulated = convert(&["--simulation"], 0);
    for schema in schemas {
        assert!(!plain.contains(schema), "{schema} without the flag");
        assert!(simulated.contains(schema), "no {schema}");
    }
}

#[test]
fn a_density_needs_a_simulation() {
    assert_eq!(convert(&["--density", "7850"], 2), "");
}

#[test]
fn a_target_without_rigid_bodies_is_refused() {
    assert_eq!(write(ASSEMBLY, "out.f3d", &["--simulation"], 1), "");
}

#[test]
fn a_loss_of_the_records_refuses_a_strict_write() {
    let strict = ["--simulation", "--reject-lossy=export"];
    assert_eq!(write(UNSTATED, "strict.cadir.json", &strict, 1), "");
    let dense = ["--simulation", "--density", "7850", "--reject-lossy=export"];
    assert_ne!(write(UNSTATED, "strict.cadir.json", &dense, 0), "");
}

#[test]
fn the_report_of_a_refused_write_has_the_losses_of_the_records() {
    let dir = tempdir().expect("temporary directory");
    let report = dir.path().join("report.json");
    let output = cadmpeg()
        .arg("convert")
        .arg(corpus(UNSTATED))
        .args(["--simulation", "--reject-lossy=export", "--report"])
        .arg(&report)
        .arg("-o")
        .arg(dir.path().join("strict.cadir.json"))
        .output()
        .expect("cadmpeg runs");
    assert_eq!(output.status.code(), Some(1));
    let report = std::fs::read_to_string(&report).expect("a report");
    let report: serde_json::Value = serde_json::from_str(&report).expect("JSON");
    let losses = report["simulation"].as_array().expect("losses");
    assert!(!losses.is_empty());
}
