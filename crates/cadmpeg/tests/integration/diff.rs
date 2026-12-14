// SPDX-License-Identifier: Apache-2.0
//! Diff: entity deltas, source metadata, and per-input reader selection.

use assert_cmd::Command;
use cadmpeg_ir::examples::unit_cube;
use predicates::prelude::{predicate, PredicateBooleanExt};
use tempfile::tempdir;

#[cfg(feature = "rhino")]
use crate::support::minimal_rhino_archive;
use crate::support::{cube_with_source, fixture};

mod design;
mod geometry;

#[test]
fn diff_reports_modified_entities_and_uses_diff_exit_codes() {
    let dir = tempdir().unwrap();
    let left = unit_cube().expect("unit cube fixture is admitted");
    let mut right = left.clone();
    let moved = right.geometry.points[0].position().get();
    right.geometry.points[0].set_position(
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x + 0.5,
            moved.y,
            moved.z,
        ))
        .expect("a finite position is a point"),
    );
    right.geometry.edges[0].tolerance =
        Some(cadmpeg_ir::scalar::PositiveLength::new(0.01).expect("positive finite tolerance"));
    right.geometry.coedges[0].sense = match right.geometry.coedges[0].sense {
        cadmpeg_ir::topology::Sense::Forward => cadmpeg_ir::topology::Sense::Reversed,
        cadmpeg_ir::topology::Sense::Reversed => cadmpeg_ir::topology::Sense::Forward,
    };
    let a = fixture(dir.path(), "a.json", &left);
    let b = fixture(dir.path(), "b.json", &right);

    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args(["diff", a.to_str().unwrap(), a.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("identical"));
    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args(["diff", a.to_str().unwrap(), b.to_str().unwrap()])
        .assert()
        .code(1)
        .stdout(
            predicate::str::contains("points: +0 -0 ~1")
                .and(predicate::str::contains("coedges: +0 -0 ~1"))
                .and(predicate::str::contains("edges: +0 -0 ~1")),
        )
        .stderr(predicate::str::is_empty());
}

#[test]
fn diff_names_omitted_products_even_without_records() {
    let dir = tempdir().unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let full = fixture(dir.path(), "full.json", &ir);
    ir.omitted_mut()
        .insert(cadmpeg_core::decode::Product::ModelingHistory);
    let partial = fixture(dir.path(), "partial.json", &ir);
    Command::cargo_bin("cadmpeg")
        .unwrap()
        .arg("diff")
        .arg(full)
        .arg(partial)
        .assert()
        .code(1)
        .stdout(predicate::str::contains("omitted: none → modeling_history"));
}

#[test]
fn diff_reports_a_scope_change_and_notes_the_sub_full_scope() {
    let dir = tempdir().unwrap();
    let left = unit_cube().expect("unit cube fixture is admitted");
    let mut right = left.clone();
    right.set_scope(cadmpeg_core::decode::ContentScope::geometry());
    let a = fixture(dir.path(), "a.json", &left);
    let b = fixture(dir.path(), "b.json", &right);

    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args(["diff", a.to_str().unwrap(), b.to_str().unwrap()])
        .assert()
        .code(1)
        .stdout(predicate::str::contains(
            "scope: model, design, process → model",
        ))
        .stderr(predicate::str::contains(format!(
            "note: {}: the document's scope excludes design, process",
            b.display()
        )));
    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args(["diff", "--json", a.to_str().unwrap(), b.to_str().unwrap()])
        .assert()
        .code(1)
        .stdout(predicate::str::contains("\"scope_change\""));
}

#[test]
fn diff_reports_a_source_attribute_change_and_exits_one() {
    let dir = tempdir().unwrap();
    let a = fixture(
        dir.path(),
        "a.json",
        &cube_with_source(&[("program_version", "1.0"), ("object_count", "3")]),
    );
    let b = fixture(
        dir.path(),
        "b.json",
        &cube_with_source(&[("program_version", "1.1"), ("object_count", "3")]),
    );

    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args(["diff", a.to_str().unwrap(), b.to_str().unwrap()])
        .assert()
        .code(1)
        .stdout(predicate::str::contains(
            "source program_version: 1.0 → 1.1",
        ))
        .stderr(predicate::str::is_empty());
}

#[test]
fn diff_reports_dialect_admission_and_declaration_changes() {
    use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
    use std::collections::BTreeMap;

    let dir = tempdir().unwrap();
    let mut left = unit_cube().expect("unit cube fixture is admitted");
    left.source = Some(cadmpeg_ir::SourceMeta::classified(
        DialectLayers::of(
            DialectMatch::admitted(cadmpeg_core::dialect_id!("synthetic:v1")).with_declared(
                BTreeMap::from([(cadmpeg_core::nonblank_literal!("version"), "1".into())]),
            ),
        ),
        BTreeMap::new(),
    ));
    let mut right = unit_cube().expect("unit cube fixture is admitted");
    right.source = Some(cadmpeg_ir::SourceMeta::classified(
        DialectLayers::of(
            DialectMatch::residual(cadmpeg_core::dialect_id!("synthetic:v1")).with_declared(
                BTreeMap::from([(cadmpeg_core::nonblank_literal!("version"), "2".into())]),
            ),
        ),
        BTreeMap::new(),
    ));
    let a = fixture(dir.path(), "a.json", &left);
    let b = fixture(dir.path(), "b.json", &right);

    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args(["diff", a.to_str().unwrap(), b.to_str().unwrap()])
        .assert()
        .code(1)
        .stdout(
            predicate::str::contains("source dialect layers:").and(
                predicate::str::contains("\"declared\":{\"version\":\"1\"}")
                    .and(predicate::str::contains("\"declared\":{\"version\":\"2\"}")),
            ),
        )
        .stderr(predicate::str::is_empty());
}

/// A document with no source metadata against one that has some must not panic.
#[test]
fn diff_handles_absent_source_metadata() {
    let dir = tempdir().unwrap();
    let mut bare = unit_cube().expect("unit cube fixture is admitted");
    bare.source = None;
    let a = fixture(dir.path(), "a.json", &bare);
    let b = fixture(
        dir.path(),
        "b.json",
        &cube_with_source(&[("object_count", "3")]),
    );

    for (left, right) in [(&a, &b), (&b, &a)] {
        Command::cargo_bin("cadmpeg")
            .unwrap()
            .args(["diff", left.to_str().unwrap(), right.to_str().unwrap()])
            .assert()
            .code(1)
            .stdout(predicate::str::contains("source format:"))
            .stderr(predicate::str::is_empty());
    }
}

#[cfg(feature = "rhino")]
#[test]
fn diff_summarizes_the_source_fidelity_sidecar_for_native_inputs() {
    let dir = tempdir().unwrap();
    let a = minimal_rhino_archive(dir.path(), "a.3dm", "50");
    let b = minimal_rhino_archive(dir.path(), "b.3dm", "50");

    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args(["diff", a.to_str().unwrap(), b.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("source fidelity: identical"));

    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args(["diff", "--json", a.to_str().unwrap(), b.to_str().unwrap()])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("\"source_fidelity\"")
                .and(predicate::str::contains("\"present\": \"both\"")),
        );
}

#[test]
fn diff_rejects_input_format_override() {
    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args(["diff", "a", "b", "--input-format", "cadir"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("unexpected argument"));
}

#[test]
fn diff_input_format_forces_the_reader_per_input() {
    let dir = tempdir().unwrap();
    let a = fixture(
        dir.path(),
        "a.cadir.json",
        &unit_cube().expect("unit cube fixture is admitted"),
    );
    let b = fixture(
        dir.path(),
        "b.cadir.json",
        &unit_cube().expect("unit cube fixture is admitted"),
    );

    // Two identical CADIR documents compare equal.
    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args(["diff", a.to_str().unwrap(), b.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("identical"));

    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args([
            "diff",
            a.to_str().unwrap(),
            b.to_str().unwrap(),
            "--input-format-a",
            "rhino",
        ])
        .assert()
        .code(2);

    // The second-input flag targets its input independently.
    Command::cargo_bin("cadmpeg")
        .unwrap()
        .args([
            "diff",
            a.to_str().unwrap(),
            b.to_str().unwrap(),
            "--input-format-b",
            "rhino",
        ])
        .assert()
        .code(2);
}
