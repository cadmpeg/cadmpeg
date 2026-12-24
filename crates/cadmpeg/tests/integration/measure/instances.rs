// SPDX-License-Identifier: Apache-2.0
//! `measure --instances`: every placed instance of an assembly's bodies.

#[cfg(feature = "step")]
use std::path::{Path, PathBuf};

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;
use predicates::prelude::predicate;
use serde_json::Value;
use tempfile::tempdir;

#[cfg(feature = "step")]
use super::only_body;
use super::{assert_measured, measure_json};
use crate::binary_support::cadmpeg;

#[cfg(feature = "step")]
fn assembly() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/measure/measure_assembly.p21")
}

#[cfg(feature = "step")]
fn cylinder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/measure/measure_cylinder_solid.p21")
}

#[cfg(feature = "step")]
#[test]
fn reports_all_placed_instances_of_step_assembly_with_totals() {
    let pi = std::f64::consts::PI;
    let path = assembly();
    let path = path.to_str().unwrap();

    let report = measure_json(&[path, "--instances"]);
    assert!(report["measure"].get("occurrence").is_none());
    let bodies = report["measure"]["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 2);

    assert_eq!(
        bodies[0]["placement"],
        cadmpeg_core::json!({
            "space": "instance",
            "chain": ["step:product:occurrence#140"],
        })
    );
    assert_measured(&bodies[0]["volume"], 3000.0 * pi, 1.0);
    super::assert_point(&bodies[0]["centroid"], [100.0, 0.0, 20.0], 110.0);
    super::assert_box(
        &bodies[0]["bbox"],
        [90.0, -10.0, 5.0],
        [110.0, 10.0, 35.0],
        110.0,
    );

    assert_eq!(
        bodies[1]["placement"],
        cadmpeg_core::json!({
            "space": "instance",
            "chain": ["step:product:occurrence#150", "step:product:occurrence#160"],
        })
    );
    assert_measured(&bodies[1]["volume"], 3000.0 * pi, 1.0);
    super::assert_point(&bodies[1]["centroid"], [20.0, 50.0, 100.0], 110.0);
    super::assert_box(
        &bodies[1]["bbox"],
        [5.0, 40.0, 90.0],
        [35.0, 60.0, 110.0],
        110.0,
    );

    let doc = &report["measure"]["document"];
    assert_eq!(doc["bodies"], 2);
    assert_eq!(doc["faces"], 6);
    assert_eq!(doc["edges"], 6);
    assert_measured(&doc["area"], 1600.0 * pi, 2000.0);
    assert_measured(&doc["closed_volume"], 6000.0 * pi, 10000.0);
    super::assert_box(&doc["bbox"], [5.0, -10.0, 5.0], [110.0, 60.0, 110.0], 110.0);

    let tsv = super::measure_text(&[path, "--instances", "--tsv"]);
    let lines: Vec<Vec<&str>> = tsv.lines().map(|line| line.split('\t').collect()).collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(&lines[0][1..3], ["space", "occurrence"]);
    assert_eq!(&lines[1][1..3], ["instance", "step:product:occurrence#140"]);
    assert_eq!(
        &lines[2][1..3],
        [
            "instance",
            "step:product:occurrence#150 > step:product:occurrence#160"
        ]
    );

    let text = super::measure_text(&[path, "--instances"]);
    assert!(
        text.contains("  chain         step:product:occurrence#140\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "  chain         step:product:occurrence#150 > step:product:occurrence#160\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("  counts        bodies 2, faces 6, edges 6"),
        "{text}"
    );
}

#[cfg(feature = "step")]
#[test]
fn single_part_with_instances_matches_model_space() {
    let pi = std::f64::consts::PI;
    let path = cylinder();
    let report = measure_json(&[path.to_str().unwrap(), "--instances"]);
    let body = only_body(&report);
    assert_eq!(
        body["placement"],
        cadmpeg_core::json!({"space": "instance", "chain": []})
    );
    assert_measured(&body["volume"], 3000.0 * pi, 1.0);
    assert_measured(
        &report["measure"]["document"]["closed_volume"],
        3000.0 * pi,
        1.0,
    );
}

#[cfg(feature = "step")]
#[test]
fn occurrence_and_instances_conflict_on_cli() {
    cadmpeg()
        .arg("measure")
        .arg(assembly())
        .args(["--instances", "--occurrence", "occurrence#140"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--instances"));
}

#[test]
fn cadir_multi_owner_assembly_and_cycle_failure_via_cli() {
    let dir = tempdir().unwrap();
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let body_id = ir.geometry.bodies[0].id.clone();

    let prod = |key: &str| ProductDefinitionId::mint(format!("test:model:product#{key}")).unwrap();
    let occ = |key: &str| OccurrenceId::mint(format!("test:model:occurrence#{key}")).unwrap();

    let mut root = ProductDefinition::root(prod("root"), ExternalDocument::default());
    root.occurrences = vec![occ("owner_a"), occ("owner_b")];

    let mut owner_a = ProductDefinition::new(prod("owner_a"), Storage::Embedded);
    owner_a.occurrences = vec![occ("insert_a")];

    let mut owner_b = ProductDefinition::new(prod("owner_b"), Storage::Embedded);
    owner_b.occurrences = vec![occ("insert_b")];

    let mut part = ProductDefinition::new(prod("part"), Storage::Embedded);
    part.bodies = vec![body_id];

    let shift_x10 = Transform::affine([
        [1.0, 0.0, 0.0, 10.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    let rot_z180_move = Transform::affine([
        [-1.0, 0.0, 0.0, 110.0],
        [0.0, -1.0, 0.0, 130.0],
        [0.0, 0.0, 1.0, 170.0],
    ])
    .unwrap();

    ir.model.product_definitions = vec![root, owner_a, owner_b, part];
    ir.model.occurrences = vec![
        Occurrence::new(occ("owner_a"), prod("owner_a"), None),
        Occurrence::new(occ("owner_b"), prod("owner_b"), Some(rot_z180_move)),
        Occurrence::new(occ("insert_a"), prod("part"), Some(shift_x10)),
        Occurrence::new(occ("insert_b"), prod("part"), Some(shift_x10)),
    ];
    ir.finalize();

    let valid_path = crate::support::fixture(dir.path(), "assembly.cadir.json", &ir);
    let report = measure_json(&[valid_path.to_str().unwrap(), "--instances"]);
    let bodies = report["measure"]["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 2);
    assert_eq!(
        bodies[0]["placement"],
        cadmpeg_core::json!({
            "space": "instance",
            "chain": ["test:model:occurrence#owner_a", "test:model:occurrence#insert_a"],
        })
    );
    assert_eq!(
        bodies[1]["placement"],
        cadmpeg_core::json!({
            "space": "instance",
            "chain": ["test:model:occurrence#owner_b", "test:model:occurrence#insert_b"],
        })
    );
    assert_measured(
        &report["measure"]["document"]["closed_volume"],
        2000.0,
        2000.0,
    );
    assert_measured(&report["measure"]["document"]["area"], 1200.0, 1200.0);

    // Now break the chain with a cycle and verify CLI + query summary.
    let mut cyclic = ir.clone();
    cyclic
        .model
        .product_definitions
        .iter_mut()
        .find(|def| def.id == prod("owner_a"))
        .unwrap()
        .occurrences
        .push(occ("owner_a"));
    let cyclic_path = crate::support::fixture(dir.path(), "cyclic.cadir.json", &cyclic);
    let saved = dir.path().join("cyclic.measure.json");
    cadmpeg()
        .arg("measure")
        .arg(&cyclic_path)
        .args(["--instances", "--report"])
        .arg(&saved)
        .assert()
        .success();
    let cyclic_report: Value = json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    assert!(cyclic_report["measure"]["bodies"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        cyclic_report["measure"]["document"]["closed_volume"]["reason"],
        "placement.occurrence-chain-broken"
    );
    cadmpeg()
        .args(["query", "summary"])
        .arg(&saved)
        .assert()
        .success()
        .stdout(predicate::str::contains("measure_unavailable\t1\n"));
}
