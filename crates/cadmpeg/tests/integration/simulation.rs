// SPDX-License-Identifier: Apache-2.0
//! `convert --simulation`.

use tempfile::tempdir;

use crate::binary_support::cadmpeg;
use crate::support::corpus;

/// An assembly of a grounded base and an arm on a hinge, both of steel.
const ASSEMBLY: &str = "f3d/joint_revolute_angle_offset_limits.f3d";

fn convert(flags: &[&str], expected: i32) -> String {
    let dir = tempdir().expect("temporary directory");
    let written = dir.path().join("out.usda");
    let output = cadmpeg()
        .arg("convert")
        .arg(corpus(ASSEMBLY))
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
