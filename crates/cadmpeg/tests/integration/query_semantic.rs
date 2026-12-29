// SPDX-License-Identifier: Apache-2.0
//! Semantic `cadmpeg query` views over typed design documents.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::configuration::{
    Arrangement, DesignConfiguration, FeatureStateOverride, OccurrenceOverride, Overrides,
    ParameterOverride,
};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::evaluation::{
    CurrentState, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::expr::{parse, Expression, Measure, MeasureKind, MeasureTarget, Neutral};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{
    ArrangementId, ConfigurationId, ContainerId, EvaluationId, FeatureId, ParameterId,
};
use cadmpeg_ir::design::nested_override::NestedOverride;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::refs::{ConfigurationRef, Evaluated, Member, Position};
use cadmpeg_ir::design::scope::{DesignScope, OccurrenceDesign};
use cadmpeg_ir::design::selection::{Anchor, OccurrencePath, PathStep, Picks, Selection, StepRef};
use cadmpeg_ir::design::units::{Unit, UnitSymbol};
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::{Body, BodyKind};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, ExternalDocument, Occurrence, ProductDefinition, Storage, IR_VERSION};

use serde_json::Value;

use crate::binary_support::cadmpeg;
use crate::query_support::write;
use crate::support::bare_feature;
use cadmpeg_test_support::design;

fn id<T>(kind: &str, key: &str) -> T
where
    T: TryFrom<String>,
    T::Error: std::fmt::Debug,
{
    T::try_from(format!("test:query:{kind}#{key}")).unwrap()
}

fn save(dir: &Path, name: &str, mut ir: CadIr) -> PathBuf {
    ir.finalize();
    write(dir, name, &ir.to_canonical_json().unwrap())
}

pub(crate) fn query_ok(args: &[&str]) -> String {
    let output = cadmpeg()
        .args(args)
        .assert()
        .success()
        .stderr("")
        .get_output()
        .clone();
    String::from_utf8(output.stdout).unwrap()
}

fn query_note(args: &[&str], note: &str) -> String {
    let output = cadmpeg()
        .args(args)
        .assert()
        .success()
        .stderr(format!("{note}\n"))
        .get_output()
        .clone();
    String::from_utf8(output.stdout).unwrap()
}

pub(crate) fn table(stdout: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let mut lines = stdout.lines();
    let header = split(lines.next().unwrap());
    (header, lines.map(split).collect())
}

fn split(line: &str) -> Vec<String> {
    line.split('\t').map(str::to_owned).collect()
}

pub(crate) fn cell<'a>(header: &[String], row: &'a [String], name: &str) -> &'a str {
    let index = header.iter().position(|column| column == name).unwrap();
    &row[index]
}

pub(crate) fn find_row<'a>(
    header: &[String],
    rows: &'a [Vec<String>],
    column: &str,
    value: &str,
) -> &'a [String] {
    rows.iter()
        .find(|row| cell(header, row, column) == value)
        .unwrap_or_else(|| panic!("no row with {column} {value}"))
}

pub(crate) fn payload(stdout: &str, view: &str) -> Vec<serde_json::Value> {
    let value: serde_json::Value =
        cadmpeg_core::serde_erase::json::from_slice(stdout.as_bytes()).unwrap();
    assert_eq!(value["command"], "query");
    assert_eq!(value["status"], "ok");
    assert_eq!(value["view"], view);
    value["payload"].as_array().unwrap().clone()
}

fn millimeters() -> Unit {
    Unit::from(UnitSymbol::Mm)
}

fn real(value: f64) -> FiniteReal {
    FiniteReal::new(value).unwrap()
}

fn neutral(text: &str, refs: &[ParameterRef], measures: &[Measure]) -> Expression {
    Expression::Neutral(Neutral(parse(text, refs, measures).unwrap()))
}

fn reference(key: &str) -> ParameterRef {
    ParameterRef::new(RefTarget::Parameter(id("parameter", key)))
}

fn length_parameter(
    key: &str,
    scope: ProductDefinitionId,
    name: &str,
    expression: Expression,
    value: f64,
) -> DesignParameter {
    DesignParameter {
        unit: Some(millimeters()),
        ..design::length_parameter(
            id("parameter", key),
            scope,
            name,
            ParameterDefinition::Expression(expression),
            Some(value),
        )
    }
}

fn feature(key: &str, name: &str, operation: FeatureOperation) -> Feature {
    Feature {
        suppressed: Some(Dimension::Literal(false)),
        ..bare_feature(id("feature", key), name, operation)
    }
}

fn extrude(key: &str, name: &str) -> Feature {
    feature(
        key,
        name,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    )
}

fn configuration(
    key: &str,
    scope: &ProductDefinitionId,
    name: &str,
    overrides: Overrides,
) -> DesignConfiguration {
    DesignConfiguration {
        overrides,
        ..crate::support::configuration(id("configuration", key), scope, name)
    }
}

fn scope_of(
    definition: ProductDefinitionId,
    roots: Vec<ContainerId>,
    active: Option<ConfigurationId>,
    current: Vec<CurrentState>,
) -> DesignScope {
    DesignScope {
        definition,
        roots,
        active_configuration: active,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current,
        unproduced: BTreeSet::new(),
        unstated: None,
    }
}

fn timeline(key: &str, members: Vec<Member>, rollback: Option<Rollback>) -> Container {
    Container::Ordered {
        name: None,
        id: id("container", key),
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback,
        placement: None,
    }
}

fn part(key: &str, label: &str, storage: Storage) -> ProductDefinition {
    let mut definition = ProductDefinition::new(id("product-definition", key), storage);
    definition.label = Some(label.to_owned());
    definition
}

fn embedded(key: &str, label: &str) -> ProductDefinition {
    part(key, label, Storage::Embedded)
}

fn root_part(key: &str, label: &str) -> ProductDefinition {
    part(
        key,
        label,
        Storage::File {
            document: ExternalDocument::default(),
            source: None,
        },
    )
}

fn solid(key: &str) -> Body {
    Body::new(id("body", key), BodyKind::Solid)
}

fn with_bodies(base: StateBase, keys: &[&str]) -> StateContent {
    let mut delta = StateDelta::default();
    delta.records.bodies = keys.iter().copied().map(solid).collect();
    StateContent { base, delta }
}

fn after(key: &str) -> Position {
    Position::After(Member::Feature(id("feature", key)))
}

#[test]
fn params_lists_the_expression_chain_and_a_config_override() {
    let dir = tempfile::tempdir().unwrap();
    let path = save(dir.path(), "params.cadir.json", params_document());
    let file = path.to_str().unwrap();
    let stdout = query_ok(&["query", "params", file]);
    let (header, rows) = table(&stdout);
    assert_eq!(
        header,
        [
            "scope",
            "id",
            "name",
            "owner",
            "value_kind",
            "unit",
            "driver",
            "expression",
            "value",
            "overridden"
        ]
    );
    assert_eq!(rows.len(), 3);
    let depth = find_row(&header, &rows, "name", "d");
    let width = find_row(&header, &rows, "name", "w");
    assert!(cell(&header, depth, "expression").contains('w'));
    assert!(cell(&header, depth, "expression").contains("5[mm]"));
    assert_eq!(cell(&header, depth, "value"), "25");
    assert_eq!(cell(&header, depth, "driver"), "expression");
    assert_eq!(cell(&header, depth, "overridden"), "no");
    assert_eq!(cell(&header, depth, "value_kind"), "length");
    assert_eq!(cell(&header, depth, "unit"), "mm");
    assert_eq!(cell(&header, width, "value"), "10");
    assert_eq!(cell(&header, width, "overridden"), "no");
    assert!(rows.iter().any(|row| cell(&header, row, "name") == "extra"));
    let scoped = query_ok(&["query", "params", file, "--scope", "Bracket"]);
    let (_, scoped_rows) = table(&scoped);
    assert_eq!(scoped_rows.len(), 2);
    assert!(scoped_rows
        .iter()
        .all(|row| cell(&header, row, "name") != "extra"));
    assert_override(&query_ok(&["query", "params", file, "--config", "Wide"]));
    assert_override(&query_ok(&["query", "params", file, "--config", "wide"]));
}

fn assert_override(stdout: &str) {
    let (header, rows) = table(stdout);
    let depth = find_row(&header, &rows, "name", "d");
    assert_eq!(cell(&header, depth, "value"), "45");
    assert_eq!(cell(&header, depth, "overridden"), "yes");
    assert_eq!(cell(&header, depth, "driver"), "expression");
    assert!(cell(&header, depth, "expression").contains('w'));
    let width = find_row(&header, &rows, "name", "w");
    assert_eq!(cell(&header, width, "value"), "10");
    assert_eq!(cell(&header, width, "overridden"), "no");
}

#[test]
fn params_json_matches_the_table_and_reads_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let mut document = params_document();
    document.finalize();
    let json = document.to_canonical_json().unwrap();
    let path = write(dir.path(), "params.cadir.json", &json);
    let stdout = query_ok(&[
        "query",
        "params",
        path.to_str().unwrap(),
        "--json",
        "--scope",
        "Bracket",
    ]);
    let rows = payload(&stdout, "params");
    assert_eq!(rows.len(), 2);
    let depth = rows.iter().find(|row| row["name"] == "d").unwrap();
    assert_eq!(depth["value"], 25.0);
    assert_eq!(depth["overridden"], false);
    assert!(depth["expression_form"].is_object());
    assert!(depth["value_form"].is_object());
    let stdin = cadmpeg()
        .args(["query", "params", "-", "--json"])
        .write_stdin(json)
        .assert()
        .success()
        .stderr("")
        .get_output()
        .stdout
        .clone();
    let rows = payload(&String::from_utf8(stdin).unwrap(), "params");
    assert_eq!(rows.len(), 3);
}

#[test]
fn params_rejects_an_unknown_scope_an_ambiguous_config_and_a_command_report() {
    let dir = tempfile::tempdir().unwrap();
    let path = save(dir.path(), "params.cadir.json", params_document());
    let file = path.to_str().unwrap();
    let missed = cadmpeg()
        .args(["query", "params", file, "--scope", "missing"])
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    let missed = String::from_utf8(missed).unwrap();
    assert!(missed.contains("no scope matches"));
    assert!(missed.contains("test:query:product-definition#bracket"));
    let ambiguous = save(dir.path(), "ambiguous.cadir.json", ambiguous_configs());
    let stderr = cadmpeg()
        .args([
            "query",
            "params",
            ambiguous.to_str().unwrap(),
            "--config",
            "Wide",
        ])
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    let stderr = String::from_utf8(stderr).unwrap();
    assert!(stderr.contains("ambiguous configuration"));
    assert!(stderr.contains("test:query:configuration#wide"));
    assert!(stderr.contains("test:query:configuration#wider"));
    let report = write(
        dir.path(),
        "report.json",
        &format!(r#"{{"ir_version":"{IR_VERSION}","command":"check","status":"ok"}}"#),
    );
    let stderr = cadmpeg()
        .args(["query", "params", report.to_str().unwrap()])
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    assert!(String::from_utf8(stderr)
        .unwrap()
        .contains("command report"));
}

#[test]
fn features_follow_the_timeline_and_a_config_suppression() {
    let dir = tempfile::tempdir().unwrap();
    let path = save(dir.path(), "features.cadir.json", features_document());
    let file = path.to_str().unwrap();
    let stdout = query_ok(&["query", "features", file]);
    let (header, rows) = table(&stdout);
    assert_eq!(
        header,
        [
            "scope",
            "container",
            "ordinal",
            "id",
            "name",
            "operation",
            "suppressed",
            "rolled_back",
            "status"
        ]
    );
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| cell(&header, row, "name") != "Loose"));
    assert_eq!(cell(&header, &rows[0], "name"), "Sheet");
    assert_eq!(cell(&header, &rows[0], "operation"), "spreadsheet");
    assert_eq!(cell(&header, &rows[0], "status"), "stateless");
    assert_eq!(cell(&header, &rows[0], "rolled_back"), "no");
    assert_eq!(cell(&header, &rows[0], "ordinal"), "0");
    assert_eq!(cell(&header, &rows[1], "name"), "Pad");
    assert_eq!(cell(&header, &rows[1], "operation"), "unresolved:extrude");
    assert_eq!(cell(&header, &rows[1], "suppressed"), "no");
    assert_eq!(cell(&header, &rows[1], "status"), "current");
    assert_eq!(cell(&header, &rows[1], "rolled_back"), "no");
    assert_eq!(cell(&header, &rows[2], "name"), "Tip");
    assert_eq!(cell(&header, &rows[2], "status"), "none");
    assert_eq!(cell(&header, &rows[2], "rolled_back"), "yes");
    let suppressed = query_ok(&["query", "features", file, "--config", "Off", "--json"]);
    let rows = payload(&suppressed, "features");
    let pad = rows.iter().find(|row| row["name"] == "Pad").unwrap();
    assert_eq!(pad["suppressed"], true);
    assert_eq!(pad["status"], "stateless");
    assert_eq!(pad["ordinal"], 1);
    let bare = save(dir.path(), "unplaced.cadir.json", unplaced_feature());
    let stdout = query_note(
        &["query", "features", bare.to_str().unwrap()],
        "(no timeline features)",
    );
    assert_eq!(
        stdout,
        "scope\tcontainer\tordinal\tid\tname\toperation\tsuppressed\trolled_back\tstatus\n"
    );
}

#[test]
fn history_lists_current_states_and_chained_evaluations() {
    let dir = tempfile::tempdir().unwrap();
    let path = save(dir.path(), "history.cadir.json", history_document());
    let file = path.to_str().unwrap();
    let stdout = query_ok(&["query", "history", file]);
    let (header, rows) = table(&stdout);
    assert_eq!(
        header,
        [
            "scope",
            "configuration",
            "kind",
            "id",
            "name",
            "position",
            "status",
            "base",
            "bodies",
            "base_depth"
        ]
    );
    assert_eq!(rows.len(), 4);
    assert_eq!(cell(&header, &rows[0], "kind"), "evaluation");
    assert_eq!(
        cell(&header, &rows[0], "id"),
        id::<EvaluationId>("evaluation", "e0").as_str()
    );
    assert_eq!(cell(&header, &rows[0], "status"), "failed");
    assert_eq!(cell(&header, &rows[0], "bodies"), "");
    assert_eq!(cell(&header, &rows[0], "base"), "");
    assert!(cell(&header, &rows[0], "position").starts_with("tool:"));
    let first = id::<EvaluationId>("evaluation", "e1");
    assert_eq!(cell(&header, &rows[1], "id"), first.as_str());
    assert_eq!(cell(&header, &rows[1], "base"), "empty");
    assert_eq!(cell(&header, &rows[1], "bodies"), "1");
    assert_eq!(cell(&header, &rows[2], "kind"), "current_state");
    assert_eq!(
        cell(&header, &rows[2], "id"),
        cell(&header, &rows[2], "position")
    );
    assert_eq!(cell(&header, &rows[2], "bodies"), "3");
    assert_eq!(cell(&header, &rows[2], "base"), "");
    assert_eq!(
        cell(&header, &rows[3], "id"),
        id::<EvaluationId>("evaluation", "e2").as_str()
    );
    assert_eq!(cell(&header, &rows[3], "base"), first.as_str());
    assert_eq!(cell(&header, &rows[3], "bodies"), "3");
    let json = payload(&query_ok(&["query", "history", file, "--json"]), "history");
    assert_eq!(json[0]["base_depth"], 0);
    assert_eq!(json[0]["bodies"], serde_json::Value::Null);
    assert_eq!(json[0]["base"], serde_json::Value::Null);
    assert_eq!(json[1]["base_depth"], 1);
    assert_eq!(json[1]["bodies"], 1);
    assert_eq!(json[2]["base_depth"], 0);
    assert_eq!(json[2]["name"], "First");
    assert_eq!(json[3]["base_depth"], 2);
    assert_eq!(json[3]["name"], "Second");
}

#[test]
fn assembly_walks_occurrences_and_counts_a_bom() {
    let dir = tempfile::tempdir().unwrap();
    let path = save(dir.path(), "assembly.cadir.json", assembly_document());
    let file = path.to_str().unwrap();
    let stdout = query_ok(&["query", "assembly", file]);
    let (header, rows) = table(&stdout);
    assert_eq!(
        header,
        [
            "path",
            "id",
            "name",
            "parent",
            "prototype",
            "prototype_name",
            "external_doc",
            "suppressed",
            "visible",
            "transform_kind"
        ]
    );
    assert_eq!(rows.len(), 3);
    let arm = id::<OccurrenceId>("occurrence", "arm");
    let bolt = id::<OccurrenceId>("occurrence", "bolt");
    let cover = id::<OccurrenceId>("occurrence", "cover");
    assert_eq!(cell(&header, &rows[0], "path"), arm.as_str());
    assert_eq!(cell(&header, &rows[0], "prototype_name"), "Arm");
    assert_eq!(cell(&header, &rows[0], "transform_kind"), "identity");
    assert_eq!(cell(&header, &rows[0], "external_doc"), "");
    assert_eq!(cell(&header, &rows[0], "parent"), "");
    assert_eq!(
        cell(&header, &rows[1], "path"),
        format!("{} > {}", arm.as_str(), bolt.as_str())
    );
    assert_eq!(cell(&header, &rows[1], "parent"), arm.as_str());
    assert_eq!(cell(&header, &rows[1], "prototype_name"), "Bolt");
    assert_eq!(cell(&header, &rows[1], "external_doc"), "bolt.par");
    assert_eq!(cell(&header, &rows[1], "transform_kind"), "similarity");
    assert_eq!(cell(&header, &rows[1], "suppressed"), "unknown");
    assert_eq!(cell(&header, &rows[1], "visible"), "unknown");
    assert_eq!(cell(&header, &rows[2], "id"), cover.as_str());
    assert_eq!(cell(&header, &rows[2], "prototype_name"), "Cover");
    assert_eq!(cell(&header, &rows[2], "external_doc"), "cover.par");
    assert_eq!(cell(&header, &rows[2], "transform_kind"), "rigid");
    assert_eq!(cell(&header, &rows[2], "visible"), "no");
    assert_eq!(cell(&header, &rows[2], "suppressed"), "unknown");
    let bom = query_ok(&["query", "assembly", file, "--bom"]);
    let (bom_header, bom_rows) = table(&bom);
    assert_eq!(
        bom_header,
        [
            "prototype",
            "prototype_name",
            "external_doc",
            "count",
            "active_count"
        ]
    );
    assert_eq!(bom_rows.len(), 3);
    assert!(bom_rows
        .iter()
        .all(|row| cell(&bom_header, row, "count") == "1"
            && cell(&bom_header, row, "active_count") == "1"));
    assert_eq!(cell(&bom_header, &bom_rows[0], "prototype_name"), "Arm");
    assert_eq!(cell(&bom_header, &bom_rows[1], "prototype_name"), "Bolt");
    assert_eq!(cell(&bom_header, &bom_rows[2], "prototype_name"), "Cover");
    let compact = query_ok(&[
        "query", "assembly", file, "--config", "compact", "--bom", "--json",
    ]);
    let rows = payload(&compact, "assembly");
    let cover_row = rows
        .iter()
        .find(|row| row["prototype_name"] == "Cover")
        .unwrap();
    assert_eq!(cover_row["count"], 1);
    assert_eq!(cover_row["active_count"], 0);
    let placed = payload(
        &query_ok(&["query", "assembly", file, "--config", "Compact", "--json"]),
        "assembly",
    );
    let cover_row = placed
        .iter()
        .find(|row| row["prototype_name"] == "Cover")
        .unwrap();
    assert_eq!(cover_row["suppressed"], true);
    assert_eq!(cover_row["visible"], false);
    assert_eq!(cover_row["transform_kind"], "rigid");
}

#[test]
fn assembly_names_a_prototype_with_a_blank_label_by_its_source_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut document = assembly_document();
    let bolt = document
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.label.as_deref() == Some("Bolt"))
        .unwrap();
    bolt.label = Some("   ".to_owned());
    bolt.source_name = Some("bolt".to_owned());
    let path = save(dir.path(), "blank.cadir.json", document);
    let (header, rows) = table(&query_ok(&["query", "assembly", path.to_str().unwrap()]));
    let bolt = id::<OccurrenceId>("occurrence", "bolt");
    let row = find_row(&header, &rows, "id", bolt.as_str());
    assert_eq!(cell(&header, row, "prototype_name"), "bolt");
}

#[test]
fn assembly_lists_each_cycle_of_definitions_that_no_root_reaches() {
    let dir = tempfile::tempdir().unwrap();
    let definition = |key: &str, placed: &[&str]| {
        let mut definition = embedded(key, key);
        definition.occurrences = placed.iter().map(|key| id("occurrence", key)).collect();
        definition
    };
    let places = |key: &str, prototype: &str| {
        occurrence(
            key,
            id("product-definition", prototype),
            Transform::identity(),
        )
    };
    let listed = |name: &str, more: Vec<ProductDefinition>, placed: Vec<Occurrence>| {
        let mut document = CadIr::empty();
        document.model.product_definitions = vec![
            definition("a", &["a-b"]),
            definition("aa", &[]),
            definition("b", &["b-a", "b-leaf"]),
            definition("c", &["c-d"]),
            definition("d", &["d-c"]),
        ];
        document.model.product_definitions.extend(more);
        document.model.occurrences = vec![
            places("a-b", "b"),
            places("b-a", "a"),
            places("b-leaf", "aa"),
            places("c-d", "d"),
            places("d-c", "c"),
        ];
        document.model.occurrences.extend(placed);
        let path = save(dir.path(), name, document);
        let (header, rows) = table(&query_ok(&["query", "assembly", path.to_str().unwrap()]));
        rows.iter()
            .map(|row| {
                let (_, key) = cell(&header, row, "id").rsplit_once('#').unwrap();
                key.to_owned()
            })
            .collect::<Vec<_>>()
    };
    let expected = ["a-b", "b-a", "b-leaf", "c-d", "d-c"];
    assert_eq!(listed("cycles.cadir.json", vec![], vec![]), expected);
    let root = vec![root_part("root", "Root")];
    assert_eq!(listed("beside-a-root.cadir.json", root, vec![]), expected);

    let above = vec![definition("y", &["y-z"]), definition("z", &["z-y", "z-b"])];
    let placed = vec![places("y-z", "z"), places("z-y", "y"), places("z-b", "b")];
    assert_eq!(
        listed("cycle-above-a-cycle.cadir.json", above, placed),
        ["c-d", "d-c", "y-z", "z-y", "z-b", "b-a", "a-b", "b-leaf"]
    );
}

#[test]
fn dependents_lists_downstream_and_upstream_reads() {
    let dir = tempfile::tempdir().unwrap();
    let path = save(dir.path(), "dependents.cadir.json", dependents_document());
    let file = path.to_str().unwrap();
    let width = id::<ParameterId>("parameter", "w");
    let downstream = query_ok(&["query", "dependents", file, "--parameter", "w"]);
    assert_dependents(&downstream);
    let by_id = query_ok(&["query", "dependents", file, "--parameter", width.as_str()]);
    assert_dependents(&by_id);
    let by_suffix = query_ok(&["query", "dependents", file, "--parameter", "#w"]);
    assert_dependents(&by_suffix);
    let upstream = query_ok(&[
        "query",
        "dependents",
        file,
        "--feature",
        "Pad",
        "--upstream",
    ]);
    let (header, rows) = table(&upstream);
    assert_eq!(
        cell(&header, find_row(&header, &rows, "name", "Pad"), "via"),
        "seed"
    );
    assert_eq!(
        cell(&header, find_row(&header, &rows, "name", "d"), "via"),
        "feature_ref"
    );
    assert_eq!(
        cell(&header, find_row(&header, &rows, "name", "w"), "via"),
        "transitive"
    );
    assert!(rows
        .iter()
        .all(|row| cell(&header, row, "name") != "span" && cell(&header, row, "name") != "Base"));
    let base = query_ok(&["query", "dependents", file, "--feature", "Base", "--json"]);
    let rows = payload(&base, "dependents");
    let span = rows.iter().find(|row| row["name"] == "span").unwrap();
    assert_eq!(span["via"], "state_read");
    let ambiguous = save(dir.path(), "widths.cadir.json", ambiguous_widths());
    let stderr = cadmpeg()
        .args([
            "query",
            "dependents",
            ambiguous.to_str().unwrap(),
            "--parameter",
            "width",
        ])
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    let stderr = String::from_utf8(stderr).unwrap();
    assert!(stderr.contains("ambiguous parameter"));
    assert!(stderr.contains("test:query:parameter#width"));
    assert!(stderr.contains("test:query:parameter#box-width"));
    let missed = cadmpeg()
        .args(["query", "dependents", file, "--feature", "absent"])
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    let missed = String::from_utf8(missed).unwrap();
    assert!(missed.contains("no feature matches"));
    assert!(missed.contains("test:query:feature#base"));
    cadmpeg()
        .args([
            "query",
            "dependents",
            file,
            "--parameter",
            "w",
            "--feature",
            "Pad",
        ])
        .assert()
        .code(2);
}

#[test]
fn dependents_follow_what_an_edit_invalidates() {
    let dir = tempfile::tempdir().unwrap();
    let mut document = dependents_document();
    document.design.evaluations.push(Evaluation {
        configuration: Some(id("configuration", "alt")),
        content: Some(with_bodies(
            StateBase::Evaluation(id("evaluation", "pad")),
            &["stored"],
        )),
        ..Evaluation::new(
            id("evaluation", "stored"),
            id("product-definition", "part"),
            Evaluated::State(after("base")),
            EvaluationStatus::Current,
        )
    });
    let path = save(dir.path(), "stored.cadir.json", document);
    let file = path.to_str().unwrap();

    let downstream = query_ok(&["query", "dependents", file, "--parameter", "w"]);
    let (header, rows) = table(&downstream);
    let ids: Vec<&str> = rows.iter().map(|row| cell(&header, row, "id")).collect();
    assert!(ids.contains(&"test:query:evaluation#pad"), "{downstream}");
    assert!(
        !ids.contains(&"test:query:evaluation#stored"),
        "{downstream}"
    );

    let upstream = query_ok(&[
        "query",
        "dependents",
        file,
        "--feature",
        "Pad",
        "--upstream",
    ]);
    let (header, rows) = table(&upstream);
    assert!(
        rows.iter().all(|row| {
            let kind = cell(&header, row, "kind");
            kind != "evaluation" && kind != "current_state"
        }),
        "{upstream}"
    );
}

#[test]
fn dependents_scope_filters_every_row() {
    let dir = tempfile::tempdir().unwrap();
    let path = save(dir.path(), "dependents.cadir.json", dependents_document());
    let file = path.to_str().unwrap();
    let scoped = query_ok(&[
        "query",
        "dependents",
        file,
        "--parameter",
        "w",
        "--scope",
        "Part",
    ]);
    let (header, rows) = table(&scoped);
    assert!(!rows.is_empty());
    assert!(rows
        .iter()
        .all(|row| cell(&header, row, "scope") == "test:query:product-definition#part"));
}

fn assert_dependents(stdout: &str) {
    let (header, rows) = table(stdout);
    assert_eq!(header, ["scope", "kind", "id", "name", "via"]);
    let width = find_row(&header, &rows, "name", "w");
    assert_eq!(cell(&header, width, "via"), "seed");
    assert_eq!(cell(&header, width, "kind"), "parameter");
    let depth = find_row(&header, &rows, "name", "d");
    assert_eq!(cell(&header, depth, "via"), "expression_ref");
    let pad = find_row(&header, &rows, "name", "Pad");
    assert_eq!(cell(&header, pad, "via"), "transitive");
    assert_eq!(cell(&header, pad, "kind"), "feature");
    assert!(rows.iter().all(|row| cell(&header, row, "name") != "span"));
    assert!(rows
        .iter()
        .all(|row| !(cell(&header, row, "kind") == "evaluation"
            && cell(&header, row, "name") == "Base")));
    let current = rows
        .iter()
        .find(|row| cell(&header, row, "kind") == "current_state")
        .unwrap();
    assert_eq!(cell(&header, current, "via"), "transitive");
    assert!(cell(&header, current, "id").contains("test:query:feature#pad"));
}

#[test]
fn empty_design_prints_headers_for_the_list_views() {
    let dir = tempfile::tempdir().unwrap();
    let path = save(dir.path(), "empty.cadir.json", CadIr::empty());
    let file = path.to_str().unwrap();
    let cases = [
        ("params", "scope\tid\tname\towner\tvalue_kind\tunit\tdriver\texpression\tvalue\toverridden\n", "(no parameters)"),
        ("features", "scope\tcontainer\tordinal\tid\tname\toperation\tsuppressed\trolled_back\tstatus\n", "(no features)"),
        ("history", "scope\tconfiguration\tkind\tid\tname\tposition\tstatus\tbase\tbodies\tbase_depth\n", "(no history)"),
        ("assembly", "path\tid\tname\tparent\tprototype\tprototype_name\texternal_doc\tsuppressed\tvisible\ttransform_kind\n", "(no occurrences)"),
    ];
    for (view, header, note) in cases {
        let stdout = query_note(&["query", view, file], note);
        assert_eq!(stdout, header);
        let json = query_note(&["query", view, file, "--json"], note);
        assert!(payload(&json, view).is_empty());
    }
    let stderr = cadmpeg()
        .args(["query", "dependents", file, "--parameter", "w"])
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    let stderr = String::from_utf8(stderr).unwrap();
    assert!(
        stderr.contains("no parameter matches \"w\" (--parameter); the document has no parameter")
    );
}

fn params_document() -> CadIr {
    let bracket: ProductDefinitionId = id("product-definition", "bracket");
    let other: ProductDefinitionId = id("product-definition", "other");
    let depth: ParameterId = id("parameter", "d");
    let mut wide = Overrides::default();
    wide.parameters.insert(
        depth,
        ParameterOverride {
            value: Some(ParameterValue::Number(real(45.0))),
            ..ParameterOverride::new()
        },
    );
    let mut document = CadIr::empty();
    document.model.product_definitions =
        vec![root_part("bracket", "Bracket"), embedded("other", "Other")];
    document.design.parameters = vec![
        length_parameter(
            "d",
            bracket.clone(),
            "d",
            neutral("2 * $0 + 5[mm]", &[reference("w")], &[]),
            25.0,
        ),
        length_parameter(
            "extra",
            other.clone(),
            "extra",
            neutral("1[mm]", &[], &[]),
            1.0,
        ),
        length_parameter("w", bracket.clone(), "w", neutral("10[mm]", &[], &[]), 10.0),
    ];
    document.design.configurations = vec![
        configuration("base", &bracket, "Base", Overrides::default()),
        configuration("wide", &bracket, "Wide", wide),
    ];
    document.design.scopes = vec![
        scope_of(
            bracket,
            Vec::new(),
            Some(id("configuration", "base")),
            Vec::new(),
        ),
        scope_of(other, Vec::new(), None, Vec::new()),
    ];
    document
}

fn ambiguous_configs() -> CadIr {
    let scope: ProductDefinitionId = id("product-definition", "bracket");
    let mut document = CadIr::empty();
    document.model.product_definitions = vec![root_part("bracket", "Bracket")];
    document.design.configurations = vec![
        configuration("wide", &scope, "Wide", Overrides::default()),
        configuration("wider", &scope, "Wide", Overrides::default()),
    ];
    document.design.scopes = vec![scope_of(
        scope,
        Vec::new(),
        Some(id("configuration", "wide")),
        Vec::new(),
    )];
    document
}

fn features_document() -> CadIr {
    let scope: ProductDefinitionId = id("product-definition", "part");
    let pad: FeatureId = id("feature", "pad");
    let mut off = Overrides::default();
    off.features.insert(
        pad,
        FeatureStateOverride {
            suppressed: Some(true),
            ..FeatureStateOverride::new()
        },
    );
    let container_id: ContainerId = id("container", "timeline");
    let container = timeline(
        "timeline",
        vec![
            Member::Feature(id("feature", "sheet")),
            Member::Feature(id("feature", "pad")),
            Member::Feature(id("feature", "tip")),
        ],
        Some(Rollback::Before(Member::Feature(id("feature", "tip")))),
    );
    let mut document = CadIr::empty();
    document.model.product_definitions = vec![root_part("part", "Part")];
    document.design.containers = vec![container];
    document.design.features = vec![
        extrude("loose", "Loose"),
        extrude("pad", "Pad"),
        feature(
            "sheet",
            "Sheet",
            FeatureOperation::Spreadsheet(id("spreadsheet", "sheet")),
        ),
        extrude("tip", "Tip"),
    ];
    document.design.spreadsheets = vec![cadmpeg_ir::design::spreadsheet::Spreadsheet::new(
        id("spreadsheet", "sheet"),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        None,
    )
    .unwrap()];
    document.design.configurations = vec![
        configuration("base", &scope, "Base", Overrides::default()),
        configuration("off", &scope, "Off", off),
    ];
    document.design.evaluations = vec![Evaluation {
        configuration: Some(id("configuration", "base")),
        content: Some(with_bodies(StateBase::Empty, &["pad"])),
        ..Evaluation::new(
            id("evaluation", "pad"),
            scope.clone(),
            Evaluated::State(after("pad")),
            EvaluationStatus::Current,
        )
    }];
    document.design.scopes = vec![scope_of(
        scope,
        vec![container_id],
        Some(id("configuration", "base")),
        Vec::new(),
    )];
    document
}

fn unplaced_feature() -> CadIr {
    let mut document = CadIr::empty();
    document.model.product_definitions = vec![root_part("part", "Part")];
    document.design.features = vec![extrude("loose", "Loose")];
    document.design.scopes = vec![scope_of(
        id("product-definition", "part"),
        Vec::new(),
        None,
        Vec::new(),
    )];
    document
}

fn history_document() -> CadIr {
    let scope: ProductDefinitionId = id("product-definition", "part");
    let base: ConfigurationId = id("configuration", "base");
    let alt: ConfigurationId = id("configuration", "alt");
    let container_id: ContainerId = id("container", "timeline");
    let container = timeline(
        "timeline",
        vec![
            Member::Feature(id("feature", "f1")),
            Member::Feature(id("feature", "f2")),
        ],
        Some(Rollback::Before(Member::Feature(id("feature", "f2")))),
    );
    let bodies = ["c1", "c2", "c3"].map(solid);
    let mut definition = root_part("part", "Part");
    definition.bodies = bodies.iter().map(|body| body.id.clone()).collect();
    let mut document = CadIr::empty();
    document.geometry.bodies = bodies.to_vec();
    document.model.product_definitions = vec![definition];
    document.design.containers = vec![container];
    document.design.features = vec![extrude("f1", "First"), extrude("f2", "Second")];
    document.design.configurations = vec![
        configuration("alt", &scope, "Alt", Overrides::default()),
        configuration("base", &scope, "Base", Overrides::default()),
    ];
    let e1: EvaluationId = id("evaluation", "e1");
    document.design.evaluations = vec![
        Evaluation {
            configuration: Some(base.clone()),
            ..Evaluation::new(
                id("evaluation", "e0"),
                scope.clone(),
                Evaluated::Tool(id("feature", "f1")),
                EvaluationStatus::Failed,
            )
        },
        Evaluation {
            configuration: Some(alt),
            content: Some(with_bodies(StateBase::Empty, &["h1"])),
            ..Evaluation::new(
                e1.clone(),
                scope.clone(),
                Evaluated::State(after("f1")),
                EvaluationStatus::Current,
            )
        },
        Evaluation {
            configuration: Some(base.clone()),
            content: Some(with_bodies(StateBase::Evaluation(e1), &["h2", "h3"])),
            ..Evaluation::new(
                id("evaluation", "e2"),
                scope.clone(),
                Evaluated::State(after("f2")),
                EvaluationStatus::Current,
            )
        },
    ];
    document.design.scopes = vec![scope_of(
        scope,
        vec![container_id],
        Some(base),
        vec![CurrentState {
            bodies: ["c1", "c2", "c3"]
                .into_iter()
                .map(|key| id::<BodyId>("body", key))
                .collect(),
            ..CurrentState::new(after("f1"), EvaluationStatus::Current)
        }],
    )];
    document
}

fn assembly_document() -> CadIr {
    let arm_id: ProductDefinitionId = id("product-definition", "arm");
    let bolt_id: ProductDefinitionId = id("product-definition", "bolt");
    let cover_id: ProductDefinitionId = id("product-definition", "cover");
    let arm = occurrence("arm", arm_id, Transform::identity());
    let bolt = occurrence("bolt", bolt_id, scale_two());
    let mut cover = occurrence("cover", cover_id, shift_x());
    cover.visible = Some(false);
    let mut machine_definition = root_part("machine", "Machine");
    machine_definition.occurrences = vec![arm.id.clone(), cover.id.clone()];
    let mut arm_definition = embedded("arm", "Arm");
    arm_definition.occurrences = vec![bolt.id.clone()];
    compact_assembly(
        vec![
            arm_definition,
            part(
                "bolt",
                "Bolt",
                Storage::External(ExternalDocument::path("bolt.par")),
            ),
            part(
                "cover",
                "Cover",
                Storage::External(ExternalDocument::path("cover.par")),
            ),
            machine_definition,
        ],
        cover.id.clone(),
        OccurrenceOverride {
            suppressed: Some(true),
            ..OccurrenceOverride::default()
        },
        vec![arm, bolt, cover],
    )
}

fn occurrence(key: &str, prototype: ProductDefinitionId, transform: Transform) -> Occurrence {
    Occurrence::new(id("occurrence", key), prototype, Some(transform))
}

fn scale_two() -> Transform {
    Transform::affine([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ])
    .unwrap()
}

fn shift_x() -> Transform {
    Transform::affine([
        [1.0, 0.0, 0.0, 10.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap()
}

fn dependents_document() -> CadIr {
    let scope: ProductDefinitionId = id("product-definition", "part");
    let depth: ParameterId = id("parameter", "d");
    let container_id: ContainerId = id("container", "timeline");
    let container = timeline(
        "timeline",
        vec![
            Member::Feature(id("feature", "base")),
            Member::Feature(id("feature", "pad")),
        ],
        Some(Rollback::End),
    );
    let mut document = CadIr::empty();
    document.model.product_definitions = vec![root_part("part", "Part")];
    document.design.containers = vec![container];
    document.design.features = vec![
        extrude("base", "Base"),
        feature(
            "pad",
            "Pad",
            FeatureOperation::Native {
                kind: cadmpeg_ir::codec_name!("test:op"),
                marker: None,
                geometry: None,
                native_options: NativeOptions::from([(
                    cadmpeg_ir::codec_name!("test:depth"),
                    NativeOption::Length(Dimension::Parameter(depth.clone())),
                )]),
                source_settings: NativeOptions::new(),
            },
        ),
    ];
    document.design.parameters = vec![
        length_parameter(
            "d",
            scope.clone(),
            "d",
            neutral("2 * $0 + 5[mm]", &[reference("w")], &[]),
            25.0,
        ),
        length_parameter(
            "span",
            scope.clone(),
            "span",
            neutral("@0", &[], &[length_measure(after("base"))]),
            1.0,
        ),
        length_parameter("w", scope.clone(), "w", neutral("10[mm]", &[], &[]), 10.0),
    ];
    document.design.configurations = vec![
        configuration("alt", &scope, "Alt", Overrides::default()),
        configuration("base", &scope, "Base", Overrides::default()),
    ];
    document.design.evaluations = vec![
        Evaluation {
            configuration: Some(id("configuration", "alt")),
            content: Some(with_bodies(StateBase::Empty, &["base"])),
            ..Evaluation::new(
                id("evaluation", "base"),
                scope.clone(),
                Evaluated::State(after("base")),
                EvaluationStatus::Current,
            )
        },
        Evaluation {
            configuration: Some(id("configuration", "alt")),
            content: Some(with_bodies(StateBase::Empty, &["pad"])),
            ..Evaluation::new(
                id("evaluation", "pad"),
                scope.clone(),
                Evaluated::State(after("pad")),
                EvaluationStatus::Current,
            )
        },
    ];
    document.design.scopes = vec![scope_of(
        scope,
        vec![container_id],
        Some(id("configuration", "base")),
        vec![CurrentState::new(after("pad"), EvaluationStatus::Current)],
    )];
    document
}

fn length_measure(at: Position) -> Measure {
    Measure {
        cached: Some(real(1.0)),
        ..Measure::new(
            MeasureKind::Length,
            MeasureTarget::Selection(Selection::new(Anchor::Pinned(at), Picks::Unread)),
        )
    }
}

fn part_lengths(rows: [(&str, &str, &str, f64); 2]) -> CadIr {
    let scope: ProductDefinitionId = id("product-definition", "part");
    let mut document = CadIr::empty();
    document.model.product_definitions = vec![root_part("part", "Part")];
    document.design.parameters = rows
        .into_iter()
        .map(|(key, name, text, value)| {
            length_parameter(key, scope.clone(), name, neutral(text, &[], &[]), value)
        })
        .collect();
    document.design.scopes = vec![scope_of(scope, Vec::new(), None, Vec::new())];
    document
}

fn ambiguous_widths() -> CadIr {
    part_lengths([
        ("box-width", "width", "2[mm]", 2.0),
        ("width", "width", "1[mm]", 1.0),
    ])
}

#[test]
fn assembly_reports_an_occurrence_after_the_rollback_as_suppressed() {
    let dir = tempfile::tempdir().unwrap();
    let arm = id::<OccurrenceId>("occurrence", "arm");
    for built in [false, true] {
        let mut document = assembly_document();
        cadmpeg_test_support::assembly::push_placing_timeline(&mut document, &arm, built);
        let path = save(dir.path(), "rolled-back.cadir.json", document);
        let stdout = query_ok(&["query", "assembly", path.to_str().unwrap()]);
        let (header, rows) = table(&stdout);
        let states: Vec<_> = rows
            .iter()
            .map(|row| cell(&header, row, "suppressed"))
            .collect();
        let expected = if built {
            ["unknown", "unknown", "unknown"]
        } else {
            ["yes", "yes", "unknown"]
        };
        assert_eq!(states, expected);
    }
}

#[test]
fn assembly_config_suppresses_a_child_of_a_scoped_subassembly() {
    let dir = tempfile::tempdir().unwrap();
    let path = save(dir.path(), "scoped.cadir.json", scoped_compact_assembly());
    let file = path.to_str().unwrap();
    let rows = payload(
        &query_ok(&["query", "assembly", file, "--config", "Compact", "--json"]),
        "assembly",
    );
    for name in ["Arm", "Bolt"] {
        let row = rows
            .iter()
            .find(|row| row["prototype_name"] == name)
            .unwrap();
        assert_eq!(row["suppressed"], true, "{name}");
    }
    let bom = payload(
        &query_ok(&[
            "query", "assembly", file, "--config", "Compact", "--bom", "--json",
        ]),
        "assembly",
    );
    let bolt = bom
        .iter()
        .find(|row| row["prototype_name"] == "Bolt")
        .unwrap();
    assert_eq!(bolt["count"], 1);
    assert_eq!(bolt["active_count"], 0);
}

#[test]
fn assembly_config_applies_a_nested_override() {
    let dir = tempfile::tempdir().unwrap();
    let path = save(dir.path(), "nested.cadir.json", nested_compact_assembly());
    let file = path.to_str().unwrap();
    let rows = payload(
        &query_ok(&["query", "assembly", file, "--config", "Compact", "--json"]),
        "assembly",
    );
    let arm = rows
        .iter()
        .find(|row| row["prototype_name"] == "Arm")
        .unwrap();
    let bolt = rows
        .iter()
        .find(|row| row["prototype_name"] == "Bolt")
        .unwrap();
    assert_eq!(arm["suppressed"], Value::Null);
    assert_eq!(bolt["suppressed"], true);
}

#[test]
fn assembly_config_does_not_count_a_prototype_override_twice() {
    let dir = tempfile::tempdir().unwrap();
    let path = save(
        dir.path(),
        "override.cadir.json",
        prototype_override_assembly(),
    );
    let file = path.to_str().unwrap();
    let rows = payload(
        &query_ok(&["query", "assembly", file, "--config", "Compact", "--json"]),
        "assembly",
    );
    let piece = id::<OccurrenceId>("occurrence", "piece");
    let slot = id::<OccurrenceId>("occurrence", "slot");
    let placed: Vec<_> = rows
        .iter()
        .filter(|row| row["id"] == piece.as_str())
        .collect();
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0]["parent"], slot.as_str());
    let bom = payload(
        &query_ok(&[
            "query", "assembly", file, "--config", "Compact", "--bom", "--json",
        ]),
        "assembly",
    );
    let piece = bom
        .iter()
        .find(|row| row["prototype_name"] == "Piece")
        .unwrap();
    assert_eq!(piece["count"], 1);
    assert_eq!(piece["active_count"], 1);

    let default_rows = payload(
        &query_ok(&["query", "assembly", file, "--json"]),
        "assembly",
    );
    assert_eq!(default_rows.len(), 1);
    assert_eq!(default_rows[0]["prototype_name"], "SubA");
}

#[test]
fn assembly_config_overrides_a_parent_selected_subassembly_configuration() {
    let mut document = scoped_compact_assembly();
    let arm_scope: ProductDefinitionId = id("product-definition", "arm");
    let arm_occurrence: OccurrenceId = id("occurrence", "arm");
    let bolt_occurrence: OccurrenceId = id("occurrence", "bolt");
    let arm_default: ConfigurationId = id("configuration", "arm-default");
    let mut arm_compact_overrides = Overrides::default();
    arm_compact_overrides.occurrences.insert(
        bolt_occurrence,
        OccurrenceOverride {
            suppressed: Some(true),
            ..OccurrenceOverride::default()
        },
    );
    document.design.configurations.push(configuration(
        "arm-default",
        &arm_scope,
        "ArmDefault",
        Overrides::default(),
    ));
    document.design.configurations.push(configuration(
        "arm-compact",
        &arm_scope,
        "ArmCompact",
        arm_compact_overrides,
    ));
    document.design.scopes[0].occurrences.insert(
        arm_occurrence,
        OccurrenceDesign {
            configuration: Some(ConfigurationRef::Local(arm_default.clone())),
            ..OccurrenceDesign::new()
        },
    );
    document.design.scopes[1].active_configuration = Some(arm_default);
    let dir = tempfile::tempdir().unwrap();
    let path = save(dir.path(), "sub-config.cadir.json", document);
    let file = path.to_str().unwrap();
    let rows = payload(
        &query_ok(&[
            "query",
            "assembly",
            file,
            "--config",
            "ArmCompact",
            "--json",
        ]),
        "assembly",
    );
    let bolt = rows
        .iter()
        .find(|row| row["prototype_name"] == "Bolt")
        .unwrap();
    assert_eq!(bolt["suppressed"], true);
}

#[test]
fn history_sorts_a_nested_container_after_its_last_feature() {
    let dir = tempfile::tempdir().unwrap();
    let path = save(dir.path(), "nested-history.cadir.json", nested_history());
    let file = path.to_str().unwrap();
    let (header, rows) = table(&query_ok(&["query", "history", file]));
    let at = |key: &str| {
        rows.iter()
            .position(|row| {
                cell(&header, row, "id") == id::<EvaluationId>("evaluation", key).as_str()
            })
            .unwrap()
    };
    assert!(at("e3") < at("e-sub"));
    assert!(at("e-sub") < at("e-f4"));
}

#[test]
fn features_treat_an_arrangement_suppression_as_stateless() {
    let dir = tempfile::tempdir().unwrap();
    let path = save(
        dir.path(),
        "arranged.cadir.json",
        arrangement_suppressed_pad(),
    );
    let file = path.to_str().unwrap();
    let rows = payload(
        &query_ok(&["query", "features", file, "--json"]),
        "features",
    );
    let pad = rows.iter().find(|row| row["name"] == "Pad").unwrap();
    assert_eq!(pad["suppressed"], true);
    assert_eq!(pad["status"], "stateless");
}

#[test]
fn active_arrangements_apply_with_no_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let path = save(
        dir.path(),
        "base-arranged.cadir.json",
        active_arrangement_document(),
    );
    let file = path.to_str().unwrap();
    let params = payload(&query_ok(&["query", "params", file, "--json"]), "params");
    let width = params.iter().find(|row| row["name"] == "w").unwrap();
    assert_eq!(width["value"], 7.0);
    assert_eq!(width["expression"], "7[mm]");
    assert_eq!(width["overridden"], true);
    let features = payload(
        &query_ok(&["query", "features", file, "--json"]),
        "features",
    );
    let pad = features.iter().find(|row| row["name"] == "Pad").unwrap();
    assert_eq!(pad["suppressed"], true);
    assert_eq!(pad["status"], "stateless");
    let tip = features.iter().find(|row| row["name"] == "Tip").unwrap();
    assert_eq!(tip["operation"], "spreadsheet");
    assert_eq!(tip["suppressed"], false);
    assert_eq!(tip["status"], "stateless");
}

#[test]
fn an_exact_parameter_name_beats_an_id_suffix() {
    let dir = tempfile::tempdir().unwrap();
    let path = save(dir.path(), "names.cadir.json", named_width());
    let file = path.to_str().unwrap();
    let rows = payload(
        &query_ok(&["query", "dependents", file, "--parameter", "w", "--json"]),
        "dependents",
    );
    let seed = rows.iter().find(|row| row["via"] == "seed").unwrap();
    assert_eq!(seed["name"], "w");
    assert_eq!(
        seed["id"],
        id::<ParameterId>("parameter", "length").as_str()
    );
    let stderr = cadmpeg()
        .args(["query", "dependents", file, "--parameter", ""])
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    let stderr = String::from_utf8(stderr).unwrap();
    assert!(stderr.contains("--parameter is empty"), "{stderr}");
}

#[cfg(feature = "step")]
#[test]
fn a_semantic_view_refuses_an_unsupported_step_dialect() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("part28.xml");
    std::fs::write(&path, b"<iso_10303_28/>").unwrap();
    let file = path.to_str().unwrap();
    let commands = [
        vec!["query", "params", file, "--from", "step"],
        vec!["query", "features", file, "--from", "step"],
        vec!["query", "history", file, "--from", "step"],
        vec!["query", "assembly", file, "--from", "step"],
        vec![
            "query",
            "dependents",
            file,
            "--from",
            "step",
            "--parameter",
            "w",
        ],
    ];
    for args in commands {
        cadmpeg().args(args).assert().code(1);
    }
}

fn compact_assembly(
    definitions: Vec<ProductDefinition>,
    target: OccurrenceId,
    change: OccurrenceOverride,
    occurrences: Vec<Occurrence>,
) -> CadIr {
    let machine: ProductDefinitionId = id("product-definition", "machine");
    let mut compact = Overrides::default();
    compact.occurrences.insert(target, change);
    let mut document = CadIr::empty();
    document.model.product_definitions = definitions;
    document.model.occurrences = occurrences;
    document.design.configurations = vec![
        configuration("compact", &machine, "Compact", compact),
        configuration("default", &machine, "Default", Overrides::default()),
    ];
    document.design.scopes = vec![scope_of(
        machine,
        Vec::new(),
        Some(id("configuration", "default")),
        Vec::new(),
    )];
    document
}

fn scoped_compact_assembly() -> CadIr {
    let arm_id: ProductDefinitionId = id("product-definition", "arm");
    let arm = occurrence("arm", arm_id.clone(), Transform::identity());
    let bolt = occurrence(
        "bolt",
        id("product-definition", "bolt"),
        Transform::identity(),
    );
    let mut machine_definition = root_part("machine", "Machine");
    machine_definition.occurrences = vec![arm.id.clone()];
    let mut arm_definition = embedded("arm", "Arm");
    arm_definition.occurrences = vec![bolt.id.clone()];
    let mut document = compact_assembly(
        vec![arm_definition, embedded("bolt", "Bolt"), machine_definition],
        arm.id.clone(),
        OccurrenceOverride {
            suppressed: Some(true),
            ..OccurrenceOverride::default()
        },
        vec![arm, bolt],
    );
    document
        .design
        .scopes
        .push(scope_of(arm_id, Vec::new(), None, Vec::new()));
    document
}

fn nested_compact_assembly() -> CadIr {
    let arm = occurrence(
        "arm",
        id("product-definition", "arm"),
        Transform::identity(),
    );
    let bolt = occurrence(
        "bolt",
        id("product-definition", "bolt"),
        Transform::identity(),
    );
    let mut machine_definition = root_part("machine", "Machine");
    machine_definition.occurrences = vec![arm.id.clone()];
    let mut arm_definition = embedded("arm", "Arm");
    arm_definition.occurrences = vec![bolt.id.clone()];
    compact_assembly(
        vec![arm_definition, embedded("bolt", "Bolt"), machine_definition],
        arm.id.clone(),
        OccurrenceOverride {
            nested: vec![NestedOverride {
                suppressed: Some(true),
                ..NestedOverride::new(OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
                    bolt.id.clone(),
                ))]))
            }],
            ..OccurrenceOverride::default()
        },
        vec![arm, bolt],
    )
}

fn prototype_override_assembly() -> CadIr {
    let sub_b: ProductDefinitionId = id("product-definition", "sub-b");
    let piece = occurrence(
        "piece",
        id("product-definition", "piece"),
        Transform::identity(),
    );
    let slot = occurrence(
        "slot",
        id("product-definition", "sub-a"),
        Transform::identity(),
    );
    let mut machine_definition = root_part("machine", "Machine");
    machine_definition.occurrences = vec![slot.id.clone()];
    let mut sub_b_definition = embedded("sub-b", "SubB");
    sub_b_definition.occurrences = vec![piece.id.clone()];
    compact_assembly(
        vec![
            embedded("sub-a", "SubA"),
            sub_b_definition,
            embedded("piece", "Piece"),
            machine_definition,
        ],
        slot.id.clone(),
        OccurrenceOverride {
            prototype: Some(sub_b),
            ..OccurrenceOverride::default()
        },
        vec![slot, piece],
    )
}

fn nested_history() -> CadIr {
    let scope: ProductDefinitionId = id("product-definition", "part");
    let sub: ContainerId = id("container", "sub");
    let timeline_id: ContainerId = id("container", "timeline");
    let mut document = CadIr::empty();
    document.model.product_definitions = vec![root_part("part", "Part")];
    document.design.containers = vec![
        timeline(
            "sub",
            vec![
                Member::Feature(id("feature", "f2")),
                Member::Feature(id("feature", "f3")),
            ],
            None,
        ),
        timeline(
            "timeline",
            vec![
                Member::Feature(id("feature", "f0")),
                Member::Feature(id("feature", "f1")),
                Member::Container(sub.clone()),
                Member::Feature(id("feature", "f4")),
            ],
            None,
        ),
    ];
    document.design.features = vec![
        extrude("f0", "F0"),
        extrude("f1", "F1"),
        extrude("f2", "F2"),
        extrude("f3", "F3"),
        extrude("f4", "F4"),
    ];
    document.design.evaluations = vec![
        stored_evaluation("e-f4", scope.clone(), Evaluated::State(after("f4"))),
        stored_evaluation(
            "e-sub",
            scope.clone(),
            Evaluated::State(Position::After(Member::Container(sub))),
        ),
        stored_evaluation("e3", scope.clone(), Evaluated::State(after("f3"))),
    ];
    document.design.scopes = vec![scope_of(scope, vec![timeline_id], None, Vec::new())];
    document
}

fn stored_evaluation(key: &str, scope: ProductDefinitionId, of: Evaluated) -> Evaluation {
    Evaluation::new(id("evaluation", key), scope, of, EvaluationStatus::Current)
}

fn arrangement_suppressed_pad() -> CadIr {
    let scope: ProductDefinitionId = id("product-definition", "part");
    let pad: FeatureId = id("feature", "pad");
    let container_id: ContainerId = id("container", "timeline");
    let mut base = configuration("base", &scope, "Base", Overrides::default());
    base.active_arrangements = BTreeSet::from([id::<ArrangementId>("arrangement", "posed")]);
    let mut overrides = Overrides::default();
    overrides.features.insert(
        pad,
        FeatureStateOverride {
            suppressed: Some(true),
            ..FeatureStateOverride::new()
        },
    );
    let mut document = CadIr::empty();
    document.model.product_definitions = vec![root_part("part", "Part")];
    document.design.containers = vec![timeline(
        "timeline",
        vec![Member::Feature(id("feature", "pad"))],
        None,
    )];
    document.design.features = vec![extrude("pad", "Pad")];
    document.design.arrangements = vec![arrangement(scope.clone(), overrides)];
    document.design.configurations = vec![base];
    document.design.evaluations = vec![Evaluation {
        configuration: Some(id("configuration", "base")),
        content: Some(with_bodies(StateBase::Empty, &["pad"])),
        ..Evaluation::new(
            id("evaluation", "pad"),
            scope.clone(),
            Evaluated::State(after("pad")),
            EvaluationStatus::Stale,
        )
    }];
    document.design.scopes = vec![scope_of(
        scope,
        vec![container_id],
        Some(id("configuration", "base")),
        Vec::new(),
    )];
    document
}

fn active_arrangement_document() -> CadIr {
    let scope: ProductDefinitionId = id("product-definition", "part");
    let width: ParameterId = id("parameter", "w");
    let pad: FeatureId = id("feature", "pad");
    let tip: FeatureId = id("feature", "tip");
    let container_id: ContainerId = id("container", "timeline");
    let mut overrides = Overrides::default();
    overrides.parameters.insert(
        width,
        ParameterOverride {
            expression: Some(neutral("7[mm]", &[], &[])),
            value: Some(ParameterValue::Number(real(7.0))),
            ..ParameterOverride::new()
        },
    );
    overrides.features.insert(
        pad,
        FeatureStateOverride {
            suppressed: Some(true),
            ..FeatureStateOverride::new()
        },
    );
    overrides.features.insert(
        tip,
        FeatureStateOverride {
            definition: Some(FeatureDefinition::new(FeatureOperation::Spreadsheet(id(
                "spreadsheet",
                "rules",
            )))),
            ..FeatureStateOverride::new()
        },
    );
    let mut scope_record = scope_of(scope.clone(), vec![container_id], None, Vec::new());
    scope_record.active_arrangements =
        BTreeSet::from([id::<ArrangementId>("arrangement", "posed")]);
    let mut document = CadIr::empty();
    document.model.product_definitions = vec![root_part("part", "Part")];
    document.design.containers = vec![timeline(
        "timeline",
        vec![
            Member::Feature(id("feature", "pad")),
            Member::Feature(id("feature", "tip")),
        ],
        None,
    )];
    document.design.features = vec![extrude("pad", "Pad"), extrude("tip", "Tip")];
    document.design.parameters = vec![length_parameter(
        "w",
        scope,
        "w",
        neutral("10[mm]", &[], &[]),
        10.0,
    )];
    document.design.spreadsheets = vec![cadmpeg_ir::design::spreadsheet::Spreadsheet::new(
        id("spreadsheet", "rules"),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        None,
    )
    .unwrap()];
    document.design.arrangements = vec![arrangement(id("product-definition", "part"), overrides)];
    document.design.scopes = vec![scope_record];
    document
}

fn arrangement(scope: ProductDefinitionId, overrides: Overrides) -> Arrangement {
    Arrangement {
        name: Some(NonBlankString::new("Posed").unwrap()),
        ..Arrangement::new(id("arrangement", "posed"), scope, overrides)
    }
}

fn named_width() -> CadIr {
    part_lengths([("raw", "raw", "1[mm]", 1.0), ("length", "w", "2[mm]", 2.0)])
}

#[test]
fn query_history_honors_service_state_chain_depth_limit() {
    let mut document = CadIr::empty();
    let scope = id::<ProductDefinitionId>("product-definition", "part");
    let container = id::<ContainerId>("container", "timeline");
    let feature = id::<FeatureId>("feature", "base");
    document
        .model
        .product_definitions
        .push(ProductDefinition::new(scope.clone(), Storage::Embedded));
    document.design.containers.push(Container::Ordered {
        id: container.clone(),
        name: None,
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(feature.clone())],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    document.design.features.push(bare_feature(
        feature.clone(),
        "Base",
        FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("test:base"),
            marker: None,
            geometry: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
    ));
    document.design.scopes.push(DesignScope {
        definition: scope.clone(),
        roots: vec![container],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    let position = Position::After(Member::Feature(feature));
    let mut base = StateBase::Empty;
    for step in 0..=2049 {
        let eval_id = id::<EvaluationId>("evaluation", &format!("step-{step}"));
        document.design.evaluations.push(Evaluation {
            content: Some(StateContent {
                base,
                delta: StateDelta::default(),
            }),
            ..Evaluation::new(
                eval_id.clone(),
                scope.clone(),
                Evaluated::State(position.clone()),
                EvaluationStatus::Current,
            )
        });
        base = StateBase::Evaluation(eval_id);
    }
    document.finalize();

    let dir = tempfile::tempdir().unwrap();
    let file = write(
        dir.path(),
        "deep-chain.cadir.json",
        &document.to_canonical_json().unwrap(),
    );
    let output = cadmpeg()
        .args(["query", "history", "--limits", "service"])
        .arg(&file)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "expected --limits service to refuse a 2050-step chain, got stdout:\n{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        stderr.contains("2048"),
        "expected chain-depth limit 2048 in stderr, got:\n{stderr}"
    );
}
