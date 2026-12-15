// SPDX-License-Identifier: Apache-2.0
//! Semantic query views on corpus files.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::binary_support::cadmpeg;
use crate::query_semantic::{cell, find_row, payload, query_ok, table};

fn corpus_file(relative: &str) -> String {
    crate::support::corpus(relative)
        .to_str()
        .expect("utf-8 path")
        .to_owned()
}

#[cfg(feature = "f3d")]
#[test]
fn params_print_values_in_the_stated_unit() {
    let file = corpus_file("f3d/reverse_normal_revolve.f3d");
    let (header, rows) = table(&query_ok(&["query", "params", &file]));
    let angle = find_row(&header, &rows, "name", "d1");
    assert_eq!(cell(&header, angle, "unit"), "deg");
    assert_eq!(cell(&header, angle, "expression"), "90[deg]");
    assert_eq!(cell(&header, angle, "value"), "90");

    let json = query_ok(&["query", "params", &file, "--json"]);
    let rows = payload(&json, "params");
    let angle = rows.iter().find(|row| row["name"] == "d1").unwrap();
    assert_eq!(angle["value"], 90.0);
    assert_eq!(angle["overridden"], false);
}

#[cfg(feature = "f3d")]
#[test]
fn history_and_features_read_the_stored_states() {
    let file = corpus_file("f3d/timeline_suppressed_rolled.f3d");
    let json = query_ok(&["query", "history", &file, "--json"]);
    let rows = payload(&json, "history");
    let extrude1 = rows
        .iter()
        .find(|row| row["kind"] == "evaluation" && row["name"] == "Extrude1")
        .unwrap();
    let measured = cadmpeg()
        .args(["measure", &file, "--evaluation", "after-260", "--json"])
        .output()
        .unwrap();
    assert_eq!(measured.status.code(), Some(0));
    let measured: Value = cadmpeg_core::serde_erase::json::from_slice(&measured.stdout).unwrap();
    let measured_bodies = measured["measure"]["bodies"].as_array().unwrap().len();
    assert_eq!(measured_bodies, 1);
    assert_eq!(extrude1["bodies"], 1);
    let current = rows
        .iter()
        .find(|row| row["kind"] == "current_state")
        .unwrap();
    assert_eq!(current["name"], "Extrude2");

    let json = query_ok(&["query", "features", &file, "--json"]);
    let rows = payload(&json, "features");
    let status = |name: &str| {
        rows.iter()
            .find(|row| row["name"] == name)
            .unwrap_or_else(|| panic!("no feature {name}"))["status"]
            .clone()
    };
    assert_eq!(status("Extrude1"), "current");
    assert_eq!(status("Extrude2"), "current");
    assert_eq!(status("Sketch2"), "stateless");
}

#[cfg(feature = "fcstd")]
#[test]
fn assembly_reports_unstated_occurrence_flags_as_unknown() {
    let file = corpus_file("freecad_fcstd/fixtures/product_assembly.FCStd");
    let (header, rows) = table(&query_ok(&[
        "query",
        "assembly",
        &file,
        "--input-format",
        "fcstd",
    ]));
    let bracket = find_row(&header, &rows, "prototype_name", "Bracket");
    assert_eq!(cell(&header, bracket, "suppressed"), "unknown");
    assert_eq!(cell(&header, bracket, "visible"), "unknown");
}

#[cfg(feature = "alibre")]
#[test]
fn assembly_names_occurrences_and_paths_their_levels() {
    let file = corpus_file("alibre/asm_nested.AD_ASM");
    let stdout = query_ok(&["query", "assembly", &file]);
    let (header, rows) = table(&stdout);
    let boxed = find_row(&header, &rows, "name", "asm_box<1>");
    assert_eq!(cell(&header, boxed, "external_doc"), "asm_box.AD_PRT");
    let parent = cell(&header, boxed, "parent");
    let id = cell(&header, boxed, "id");
    assert_eq!(cell(&header, boxed, "path"), format!("{parent} > {id}"));

    let json = query_ok(&["query", "assembly", &file, "--json"]);
    let rows = payload(&json, "assembly");
    let boxed = rows.iter().find(|row| row["name"] == "asm_box<1>").unwrap();
    assert_eq!(boxed["path"], cadmpeg_core::json!([parent, id]));
}

#[cfg(feature = "alibre")]
#[test]
fn features_report_unstated_suppression_as_unknown() {
    let file = corpus_file("alibre/box.AD_PRT");
    let (header, rows) = table(&query_ok(&["query", "features", &file]));
    let extrude = find_row(&header, &rows, "name", "E1");
    assert_eq!(cell(&header, extrude, "suppressed"), "unknown");
    let json = query_ok(&["query", "features", &file, "--json"]);
    let rows = payload(&json, "features");
    let extrude = rows.iter().find(|row| row["name"] == "E1").unwrap();
    assert_eq!(extrude["suppressed"], Value::Null);
}

#[cfg(feature = "sldprt")]
#[test]
fn params_name_the_owner_of_equal_names() {
    let file = corpus_file("sldprt/cut_blind_default.SLDPRT");
    let (header, rows) = table(&query_ok(&["query", "params", &file]));
    let named: Vec<&Vec<String>> = rows
        .iter()
        .filter(|row| cell(&header, row, "name") == "D1")
        .collect();
    assert!(named.len() >= 2, "{rows:?}");
    let owners: BTreeSet<&str> = named
        .iter()
        .map(|row| cell(&header, row, "owner"))
        .collect();
    assert_eq!(owners.len(), named.len(), "{rows:?}");
    assert!(owners.iter().all(|owner| !owner.is_empty()), "{rows:?}");
}

#[cfg(feature = "alibre")]
#[test]
fn a_selector_miss_reads_the_same_in_every_command() {
    let file = corpus_file("alibre/box.AD_PRT");
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.cadir.json");
    let runs: [Vec<&str>; 3] = [
        vec!["query", "params", &file, "--scope", "absent"],
        vec!["measure", &file, "--config", "Base", "--scope", "absent"],
        vec![
            "edit",
            &file,
            "-o",
            out.to_str().unwrap(),
            "--config",
            "Base",
            "--scope",
            "absent",
        ],
    ];
    for args in runs {
        let output = cadmpeg().args(&args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.contains("no scope matches \"absent\" (--scope); candidates: "),
            "{args:?}: {stderr}"
        );
        assert!(
            stderr.contains("pass an exact id, a name, or a unique id suffix"),
            "{args:?}: {stderr}"
        );
    }
}
