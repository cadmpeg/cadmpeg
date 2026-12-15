// SPDX-License-Identifier: Apache-2.0
//! `diff --design`: resolved parameters and features, without entity IDs.

use std::collections::{BTreeMap, BTreeSet};

use assert_cmd::Command;
use cadmpeg_core::decode::ContentScope;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{parse, Expression, Neutral};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, ParameterId};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::{CadIr, ProductDefinition, Storage};
use serde_json::Value;
use tempfile::tempdir;

use crate::support::fixture;

fn cadmpeg() -> Command {
    Command::cargo_bin("cadmpeg").unwrap()
}

fn run(args: &[&str]) -> (Option<i32>, Value, Vec<u8>) {
    let output = cadmpeg().args(args).output().unwrap();
    let report = cadmpeg_core::serde_erase::json::from_slice(&output.stdout).unwrap_or_else(|_| {
        panic!(
            "diff status {:?} stderr {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        )
    });
    (output.status.code(), report, output.stdout)
}

#[test]
fn design_diff_agree_exits_0_and_structural_diff_exits_1() {
    let dir = tempdir().unwrap();
    let left = fixture(dir.path(), "a.cadir.json", &part("left", 25.0, "Extrude1"));
    let right = fixture(dir.path(), "b.cadir.json", &part("right", 25.0, "Extrude1"));
    let left = left.to_str().unwrap();
    let right = right.to_str().unwrap();

    let structural = cadmpeg().args(["diff", left, right]).output().unwrap();
    assert_eq!(structural.status.code(), Some(1));

    let output = cadmpeg()
        .args(["diff", left, right, "--design"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.ends_with("\nverdict: agree\n"), "{text}");
    assert!(text.contains(
        "note: semantic projection match only; verify behavioral equivalence with parameter edits and rebuilds"
    ));
}

#[test]
fn design_diff_disagree_and_inconclusive_exit_1() {
    let dir = tempdir().unwrap();
    let left = fixture(dir.path(), "a.cadir.json", &part("left", 25.0, "Extrude1"));
    let value = fixture(dir.path(), "b.cadir.json", &part("right", 30.0, "Extrude1"));
    let renamed = fixture(dir.path(), "c.cadir.json", &part("right", 25.0, "Pad1"));
    let empty_a = fixture(dir.path(), "empty-a.cadir.json", &CadIr::empty());
    let empty_b = fixture(dir.path(), "empty-b.cadir.json", &CadIr::empty());

    let (code, report, _) = run(&[
        "diff",
        left.to_str().unwrap(),
        value.to_str().unwrap(),
        "--design",
        "--json",
    ]);
    assert_eq!(code, Some(1), "{report}");
    assert_eq!(report["design"]["verdict"], "disagree");
    assert_eq!(report["verdict"], "disagree");
    assert_eq!(report["different"], true);

    let renamed_run = cadmpeg()
        .args([
            "diff",
            left.to_str().unwrap(),
            renamed.to_str().unwrap(),
            "--design",
        ])
        .output()
        .unwrap();
    assert_eq!(renamed_run.status.code(), Some(1));
    let text = String::from_utf8(renamed_run.stdout).unwrap();
    assert!(
        text.contains("inconclusive design.ambiguous-feature: Extrude1, Pad1; "),
        "{text}"
    );
    assert!(
        text.ends_with("\nverdict: inconclusive (design.ambiguous-feature)\n"),
        "{text}"
    );

    let (code, report, _) = run(&[
        "diff",
        empty_a.to_str().unwrap(),
        empty_b.to_str().unwrap(),
        "--design",
        "--json",
    ]);
    assert_eq!(code, Some(1), "{report}");
    assert_eq!(report["design"]["verdict"], "inconclusive");
    let reason = &report["design"]["inconclusive_reasons"][0];
    assert_eq!(reason["code"], "design.no-history");
    assert_eq!(reason["subjects"], cadmpeg_core::json!([]));
    assert!(reason["next_step"].as_str().unwrap().contains("--geometry"));
    assert_eq!(report["verdict"], "inconclusive");
    assert_eq!(report["different"], false);
}

#[test]
fn design_diff_json_is_a_command_report() {
    let dir = tempdir().unwrap();
    let left = fixture(dir.path(), "a.cadir.json", &part("left", 25.0, "Extrude1"));
    let right = fixture(dir.path(), "b.cadir.json", &part("right", 25.0, "Extrude1"));
    let (code, report, stdout) = run(&[
        "diff",
        left.to_str().unwrap(),
        right.to_str().unwrap(),
        "--design",
        "--json",
    ]);
    assert_eq!(code, Some(0), "{report}");
    assert_eq!(report["command"], "diff");
    assert_eq!(report["status"], "ok");
    assert_eq!(report["verdict"], "agree");
    assert_eq!(report["design"]["verdict"], "agree");
    assert_eq!(report["different"], false);
    assert!(report["diff"].is_object());
    assert!(report.get("geometry").is_none());

    let summarized = cadmpeg()
        .args(["query", "summary", "-"])
        .write_stdin(stdout)
        .output()
        .unwrap();
    assert!(summarized.status.success(), "{summarized:?}");
    let rows = String::from_utf8(summarized.stdout).unwrap();
    assert!(rows.contains("kind\tcommand report"), "{rows}");
    assert!(rows.contains("command\tdiff"), "{rows}");
    assert!(rows.contains("status\tok"), "{rows}");
}

#[test]
fn geometry_and_design_compose() {
    let dir = tempdir().unwrap();
    let left = fixture(dir.path(), "a.cadir.json", &cube("left", 25.0));
    let same = fixture(dir.path(), "b.cadir.json", &cube("right", 25.0));
    let changed = fixture(dir.path(), "c.cadir.json", &cube("right", 30.0));
    let left = left.to_str().unwrap();
    let same = same.to_str().unwrap();
    let changed = changed.to_str().unwrap();

    let (code, report, _) = run(&["diff", left, same, "--geometry", "--design", "--json"]);
    assert_eq!(code, Some(0), "{report}");
    assert_eq!(report["verdict"], "agree");
    assert_eq!(report["design"]["verdict"], "agree");
    assert_eq!(report["geometry"]["comparison"]["verdict"], "agree");
    assert_eq!(report["different"], false);
    assert!(report["diff"].is_object());

    let (code, report, _) = run(&["diff", left, changed, "--geometry", "--design", "--json"]);
    assert_eq!(code, Some(1), "{report}");
    assert_eq!(report["geometry"]["comparison"]["verdict"], "agree");
    assert_eq!(report["design"]["verdict"], "disagree");
    assert_eq!(report["verdict"], "disagree");
    assert_eq!(report["different"], true);
}

#[test]
fn design_diff_refuses_a_scope_that_excludes_design() {
    let dir = tempdir().unwrap();
    let design = fixture(
        dir.path(),
        "design_doc.cadir.json",
        &part("left", 25.0, "Extrude1"),
    );
    let mut geometry = CadIr::empty();
    geometry.set_scope(ContentScope::geometry());
    let geometry = fixture(dir.path(), "geometry_only_scope_doc.cadir.json", &geometry);
    let (code, report, _) = run(&[
        "diff",
        design.to_str().unwrap(),
        geometry.to_str().unwrap(),
        "--design",
        "--json",
    ]);
    assert_eq!(code, Some(1), "{report}");
    assert_eq!(report["status"], "refused");
    assert_eq!(report["refusal"]["code"], "insufficient_depth");
    assert_eq!(report["refusal"]["depth"]["needed"], "design");
    assert_eq!(report["refusal"]["depth"]["recorded"], "geometry");
    assert!(report.get("verdict").is_none(), "{report}");
    assert!(report.get("design").is_none(), "{report}");
}

#[cfg(feature = "sldprt")]
#[test]
fn design_diff_of_one_part_agrees_with_itself() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/sldprt/solidworks-2026_P01a.sldprt");
    let path = path.to_str().unwrap();
    let output = cadmpeg()
        .args(["diff", path, path, "--design"])
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{text}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(text.ends_with("\nverdict: agree\n"), "{text}");
}

fn part(side: &str, width: f64, feature: &str) -> CadIr {
    let mut ir = CadIr::empty();
    let definition = definition_id(side);
    ir.model.product_definitions.push(ProductDefinition::new(
        definition.clone(),
        Storage::Embedded,
    ));
    push_design(&mut ir, side, definition, width, feature);
    ir.finalize();
    ir
}

fn cube(side: &str, width: f64) -> CadIr {
    let mut ir = unit_cube().unwrap();
    let definition = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap()
        .id
        .clone();
    push_design(&mut ir, side, definition, width, "Extrude1");
    ir.finalize();
    ir
}

fn push_design(
    ir: &mut CadIr,
    side: &str,
    definition: ProductDefinitionId,
    width: f64,
    feature_name: &str,
) {
    let feature = feature_id(side);
    let container = container_id(side);
    ir.design
        .parameters
        .push(width_parameter(side, &definition, width));
    ir.design
        .features
        .push(extrude(feature.clone(), feature_name));
    ir.design.containers.push(Container::Ordered {
        name: None,
        id: container.clone(),
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(feature)],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    ir.design.scopes.push(DesignScope {
        definition,
        roots: vec![container],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
}

fn width_parameter(side: &str, scope: &ProductDefinitionId, width: f64) -> DesignParameter {
    let text = format!("{width}[mm]");
    DesignParameter {
        id: parameter_id(side),
        scope: scope.clone(),
        owner: None,
        position: None,
        name: Some(NonBlankString::new("w").unwrap()),
        kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
        unit: Some(Unit(vec![UnitFactor {
            symbol: UnitSymbol::Mm,
            power: std::num::NonZeroI8::new(1).unwrap(),
        }])),
        definition: ParameterDefinition::Expression(Expression::Neutral(Neutral(
            parse(&text, &[], &[]).unwrap(),
        ))),
        value: Some(ParameterValue::Number(FiniteReal::new(width).unwrap())),
        display: None,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    }
}

fn extrude(id: FeatureId, name: &str) -> Feature {
    Feature {
        id,
        name: Some(name.to_owned()),
        suppressed: Some(Dimension::Literal(false)),
        definition: FeatureDefinition {
            operation: FeatureOperation::unresolved(OperationFamily::Extrude),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: None,
    }
}

fn id<T>(side: &str, kind: &str) -> T
where
    T: TryFrom<String>,
    T::Error: std::fmt::Debug,
{
    T::try_from(format!("test:design-diff:{kind}#{side}")).unwrap()
}

fn parameter_id(side: &str) -> ParameterId {
    id(side, "parameter")
}

fn feature_id(side: &str) -> FeatureId {
    id(side, "feature")
}

fn definition_id(side: &str) -> ProductDefinitionId {
    id(side, "product-definition")
}

fn container_id(side: &str) -> ContainerId {
    id(side, "container")
}

#[cfg(any(
    feature = "fcstd",
    feature = "alibre",
    feature = "sldprt",
    feature = "step"
))]
fn corpus_file(relative: &str) -> String {
    crate::support::corpus(relative)
        .to_str()
        .expect("utf-8 path")
        .to_owned()
}

#[cfg(any(feature = "fcstd", feature = "alibre", feature = "sldprt"))]
fn params_rows(file: &str) -> usize {
    let output = cadmpeg()
        .args(["query", "params", file, "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let report: Value = cadmpeg_core::serde_erase::json::from_slice(&output.stdout).unwrap();
    report["payload"].as_array().unwrap().len()
}

#[cfg(any(feature = "fcstd", feature = "alibre", feature = "sldprt"))]
fn assert_agrees_with_itself(file: &str) {
    let (code, report, _) = run(&["diff", file, file, "--design", "--json"]);
    assert_eq!(code, Some(0), "{report:#}");
    assert_eq!(report["verdict"], "agree", "{report:#}");
    assert_eq!(report["different"], false);
    let parameters = &report["design"]["parameters"];
    assert_eq!(
        parameters["matched"].as_array().unwrap().len(),
        params_rows(file),
        "{parameters:#}"
    );
    assert!(parameters["only_in_a"].as_array().unwrap().is_empty());
    assert!(parameters["only_in_b"].as_array().unwrap().is_empty());
}

#[cfg(feature = "fcstd")]
#[test]
fn a_freecad_design_agrees_with_itself() {
    assert_agrees_with_itself(&corpus_file("freecad_fcstd/fixtures/design_history.FCStd"));
}

#[cfg(feature = "alibre")]
#[test]
fn an_alibre_part_agrees_with_itself_under_unknown_suppression() {
    let file = corpus_file("alibre/box.AD_PRT");
    assert_agrees_with_itself(&file);
    let (_, report, _) = run(&["diff", &file, &file, "--design", "--json"]);
    let features = report["design"]["features"]["matched"].as_array().unwrap();
    let extrude = features.iter().find(|row| row["name"] == "E1").unwrap();
    assert_eq!(extrude["a_suppressed"], Value::Null);
    assert_eq!(extrude["b_suppressed"], Value::Null);
}

#[cfg(feature = "sldprt")]
#[test]
fn a_reported_parameter_name_selects_that_parameter_in_edit() {
    let file = corpus_file("sldprt/cut_blind_default.SLDPRT");
    assert_agrees_with_itself(&file);
    let (_, report, _) = run(&["diff", &file, &file, "--design", "--json"]);
    let names: Vec<String> = report["design"]["parameters"]["matched"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap().to_owned())
        .collect();
    assert!(
        names.iter().filter(|name| name.ends_with("D1")).count() >= 2,
        "{names:?}"
    );
    let dir = tempdir().unwrap();
    let out = dir.path().join("out.cadir.json");
    let mut applied = 0;
    for name in &names {
        let output = cadmpeg()
            .args([
                "edit",
                &file,
                "-o",
                out.to_str().unwrap(),
                "--dry-run",
                "--set",
                &format!("{name}=7mm"),
            ])
            .output()
            .unwrap();
        applied += usize::from(output.status.success());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(!stderr.contains("no parameter matches"), "{name}: {stderr}");
        assert!(!stderr.contains("ambiguous parameter"), "{name}: {stderr}");
    }
    assert!(applied > 0, "{names:?}");
}

#[cfg(feature = "step")]
#[test]
fn a_document_without_history_is_inconclusive_and_not_different() {
    let file = corpus_file("alibre/box.stp");
    let (code, report, _) = run(&["diff", &file, &file, "--design", "--json"]);
    assert_eq!(code, Some(1), "{report:#}");
    assert_eq!(report["verdict"], "inconclusive");
    assert_eq!(report["different"], false);
    let reasons = report["design"]["inconclusive_reasons"].as_array().unwrap();
    assert_eq!(reasons.len(), 1, "{reasons:#?}");
    assert_eq!(reasons[0]["code"], "design.no-history");
    assert!(!reasons[0]["next_step"].as_str().unwrap().is_empty());

    let output = cadmpeg()
        .args(["diff", &file, &file, "--design", "--geometry"])
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("\ngeometry verdict: agree"), "{text}");
    assert!(
        text.contains("\ndesign verdict: inconclusive (design.no-history)"),
        "{text}"
    );
    assert!(text.ends_with("\nverdict: inconclusive\n"), "{text}");
}
