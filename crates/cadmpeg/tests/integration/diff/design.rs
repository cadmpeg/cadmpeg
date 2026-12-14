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
    assert!(text.contains("design diff: agree\n"), "{text}");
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
    assert!(text.contains("design diff: inconclusive\n"), "{text}");
    assert!(
        text.contains("inconclusive: ambiguous_feature_correspondence"),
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
    assert_eq!(
        report["design"]["inconclusive_reasons"][0],
        "no_design_history"
    );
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
    assert!(text.contains("design diff: agree\n"), "{text}");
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
