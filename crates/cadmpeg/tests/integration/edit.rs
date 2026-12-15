// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg edit`: parameter and configuration edits, and the write gates.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use assert_cmd::Command;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::configuration::{
    DesignConfiguration, FeatureStateOverride, Overrides, ParameterOverride,
};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::evaluation::{
    CurrentState, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::expr::{parse, Expression, Measure, Neutral};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId, EvaluationId, FeatureId, ParameterId};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::{CadIr, ReadOptions};
use predicates::prelude::{predicate, PredicateBooleanExt};
use tempfile::tempdir;

use crate::support::fixture;

fn identity<T>(text: &str) -> T
where
    T: TryFrom<String>,
    T::Error: std::fmt::Debug,
{
    T::try_from(text.to_owned()).unwrap_or_else(|error| panic!("identity {text}: {error:?}"))
}

fn expression(text: &str, refs: &[ParameterRef]) -> Expression {
    let measures: &[Measure] = &[];
    Expression::Neutral(Neutral(
        parse(text, refs, measures).unwrap_or_else(|error| panic!("expression {text}: {error}")),
    ))
}

fn real(value: f64) -> FiniteReal {
    FiniteReal::new(value).unwrap_or_else(|| panic!("{value} is not finite"))
}

fn parameter(
    id: ParameterId,
    scope: &cadmpeg_ir::ids::ProductDefinitionId,
    name: &str,
    definition: ParameterDefinition,
    value: f64,
) -> DesignParameter {
    DesignParameter {
        id,
        scope: scope.clone(),
        owner: None,
        position: None,
        name: NonBlankString::new(name.to_owned()),
        kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
        unit: None,
        definition,
        value: Some(ParameterValue::Number(real(value))),
        display: None,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    }
}

fn configuration(
    id: ConfigurationId,
    scope: &cadmpeg_ir::ids::ProductDefinitionId,
    name: &str,
) -> DesignConfiguration {
    DesignConfiguration {
        id,
        scope: scope.clone(),
        name: NonBlankString::new(name.to_owned()),
        position: None,
        parent: None,
        comment: None,
        overrides: Overrides::default(),
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        unstated: None,
        native_ref: None,
    }
}

/// A cube whose width parameter `w` is 20 mm and whose driven parameter `d`
/// is `w + 35 mm`. `cfg_current` stores the cube; `cfg2` and `cfg_stale` do not.
fn parametric_cube() -> CadIr {
    let mut document = unit_cube().expect("unit cube fixture is admitted");
    let body = document
        .geometry
        .bodies
        .first()
        .expect("unit cube has a body")
        .id
        .clone();
    let scope = document
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.bodies.contains(&body))
        .unwrap_or_else(|| panic!("the cube body has no owner"))
        .id
        .clone();
    let container: ContainerId = identity("test:edit:container#timeline");
    let feature: FeatureId = identity("test:edit:feature#width");
    let width: ParameterId = identity("test:edit:parameter#w");
    let driven: ParameterId = identity("test:edit:parameter#d");
    let base: ConfigurationId = identity("test:edit:configuration#base");
    let cfg2: ConfigurationId = identity("test:edit:configuration#cfg2");
    let cfg_current: ConfigurationId = identity("test:edit:configuration#cfg_current");
    let cfg_stale: ConfigurationId = identity("test:edit:configuration#cfg_stale");
    let evaluation: EvaluationId = identity("test:edit:evaluation#cfg_current");
    let position = Position::After(Member::Feature(feature.clone()));
    document.design.containers.push(Container::Ordered {
        id: container.clone(),
        name: None,
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(feature.clone())],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    document.design.features.push(Feature {
        id: feature,
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation: FeatureOperation::Native {
                kind: cadmpeg_ir::codec_name!("test:width"),
                marker: None,
                native_options: NativeOptions::from([(
                    cadmpeg_ir::codec_name!("test:length"),
                    NativeOption::Length(Dimension::Parameter(width.clone())),
                )]),
                source_settings: NativeOptions::new(),
            },
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: None,
    });
    document.design.parameters.push(parameter(
        width.clone(),
        &scope,
        "w",
        ParameterDefinition::Expression(expression("20[mm]", &[])),
        20.0,
    ));
    document.design.parameters.push(parameter(
        driven,
        &scope,
        "d",
        ParameterDefinition::Expression(expression(
            "$0 + 35[mm]",
            &[ParameterRef {
                target: RefTarget::Parameter(width),
                through: None,
            }],
        )),
        55.0,
    ));
    for (id, name) in [
        (base.clone(), "base"),
        (cfg2, "cfg2"),
        (cfg_current.clone(), "cfg_current"),
        (cfg_stale, "cfg_stale"),
    ] {
        document
            .design
            .configurations
            .push(configuration(id, &scope, name));
    }
    document.design.scopes.push(DesignScope {
        definition: scope.clone(),
        roots: vec![container],
        active_configuration: Some(base),
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: vec![CurrentState {
            at: position.clone(),
            bodies: vec![body],
            poses: BTreeMap::new(),
            status: EvaluationStatus::Current,
            native_ref: None,
        }],
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    let delta = StateDelta {
        records: document.geometry.clone(),
        ..StateDelta::default()
    };
    document.design.evaluations.push(Evaluation {
        id: evaluation,
        scope,
        configuration: Some(cfg_current),
        of: Evaluated::State(position),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Empty,
            delta,
        }),
        native_ref: None,
    });
    document.finalize();
    document
}

fn prepared() -> tempfile::TempDir {
    let dir = tempdir().expect("temporary directory");
    fixture(dir.path(), "input.cadir.json", &parametric_cube());
    dir
}

fn run(dir: &Path, args: &[&str]) -> assert_cmd::assert::Assert {
    Command::cargo_bin("cadmpeg")
        .expect("cadmpeg binary")
        .current_dir(dir)
        .args(args)
        .assert()
}

fn report_on_stdout(asserted: &assert_cmd::assert::Assert) -> serde_json::Value {
    cadmpeg_core::serde_erase::json::from_slice(&asserted.get_output().stdout)
        .expect("stdout is a JSON command report")
}

fn number(value: &serde_json::Value) -> f64 {
    value
        .as_f64()
        .unwrap_or_else(|| panic!("a JSON number, got {value}"))
}

fn cached_number(document: &CadIr, name: &str) -> f64 {
    let parameter = document
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|stored| stored.as_str() == name)
        })
        .unwrap_or_else(|| panic!("parameter {name}"));
    match &parameter.value {
        Some(ParameterValue::Number(value)) => value.get(),
        other => panic!("{name} cache is {other:?}"),
    }
}

fn read_output(path: &Path) -> CadIr {
    let bytes = fs::read(path).expect("read the output");
    CadIr::read(&bytes, &ReadOptions::default())
        .expect("read the edited CADIR")
        .without_sidecar()
        .0
}

fn entry<'a>(entries: &'a serde_json::Value, field: &str, suffix: &str) -> &'a serde_json::Value {
    entries
        .as_array()
        .unwrap_or_else(|| panic!("{field} is an array"))
        .iter()
        .find(|entry| entry[field].as_str().is_some_and(|id| id.ends_with(suffix)))
        .unwrap_or_else(|| panic!("no {field} ending in {suffix}: {entries}"))
}

#[test]
fn set_recomputes_the_driven_parameter_and_reports_the_impact() {
    let dir = prepared();
    let output = dir.path().join("out.cadir.json");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "w=30mm",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ],
    )
    .success();
    let report = report_on_stdout(&asserted);
    assert_eq!(report["command"], "edit");
    assert_eq!(report["status"], "ok");
    let applied = entry(&report["edit"]["applied_edits"], "parameter", "#w");
    assert_eq!(applied["name"], "w");
    assert_eq!(applied["requested"], "30mm");
    assert_eq!(applied["changed"], true);
    assert_eq!(number(&applied["old_value"]["value"]), 20.0);
    assert_eq!(applied["old_value"]["unit"], "mm");
    assert_eq!(number(&applied["new_value"]["value"]), 30.0);
    assert_eq!(applied["new_value"]["unit"], "mm");
    let recomputed = report["edit"]["recomputed_parameters"]
        .as_array()
        .expect("recomputed_parameters");
    assert!(
        !recomputed.iter().any(|change| change["parameter"]
            .as_str()
            .is_some_and(|id| id.ends_with("#w"))),
        "the edited parameter is not recomputed: {recomputed:?}"
    );
    let driven = entry(&report["edit"]["recomputed_parameters"], "parameter", "#d");
    assert_eq!(driven["name"], "d");
    assert_eq!(number(&driven["old_value"]["value"]), 55.0);
    assert_eq!(number(&driven["new_value"]["value"]), 65.0);
    let features = report["edit"]["affected_features"]
        .as_array()
        .expect("affected_features");
    assert!(
        features.iter().any(|feature| feature["id"]
            .as_str()
            .is_some_and(|id| id.ends_with("#width"))),
        "{features:?}"
    );
    let states = report["edit"]["invalidated_states"]
        .as_array()
        .expect("invalidated_states");
    assert!(
        states.iter().any(|state| state["new_status"] == "stale"),
        "{states:?}"
    );
    let document = read_output(&output);
    assert_eq!(cached_number(&document, "w"), 30.0);
    assert_eq!(cached_number(&document, "d"), 65.0);
}

#[test]
fn config_switches_the_active_configuration() {
    let dir = prepared();
    let output = dir.path().join("out.cadir.json");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--config",
            "cfg2",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ],
    )
    .success();
    let report = report_on_stdout(&asserted);
    assert_eq!(report["status"], "ok");
    let applied = &report["edit"]["applied_edits"][0];
    assert!(
        applied["new_configuration"]
            .as_str()
            .is_some_and(|id| id.ends_with("#cfg2")),
        "{applied}"
    );
    let document = read_output(&output);
    let active = document.design.scopes[0]
        .active_configuration
        .as_ref()
        .expect("active configuration");
    assert!(active.as_str().ends_with("#cfg2"), "{}", active.as_str());
}

#[test]
fn a_driven_parameter_refuses_the_whole_edit() {
    let dir = prepared();
    let output = dir.path().join("out.cadir.json");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "w=30mm",
            "--set",
            "d=50mm",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ],
    )
    .code(1)
    .stderr(predicate::str::contains(
        "--set d=50mm: d is an expression of w; set w instead",
    ));
    let report = report_on_stdout(&asserted);
    assert_eq!(report["refusal"]["code"], "edit_rejected");
    assert!(!output.exists());
}

#[test]
fn a_bare_number_on_a_length_is_a_kind_mismatch() {
    let dir = prepared();
    let output = dir.path().join("out.cadir.json");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "w=30",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ],
    )
    .code(1)
    .stderr(predicate::str::contains(
        "--set w=30: w has the kind length; pass a number with a unit of that quantity, such as 30mm",
    ));
    let report = report_on_stdout(&asserted);
    assert_eq!(report["refusal"]["code"], "edit_rejected");
    assert!(!output.exists());
}

#[test]
fn a_set_without_an_equals_is_an_operational_error() {
    let dir = prepared();
    let output = dir.path().join("out.cadir.json");
    run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "badtoken",
            "-o",
            "out.cadir.json",
        ],
    )
    .code(2);
    assert!(!output.exists());
}

#[test]
fn set_and_config_conflict() {
    let dir = prepared();
    run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "w=30mm",
            "--config",
            "cfg2",
        ],
    )
    .code(2)
    .stderr(predicate::str::contains("cannot be used with"));
}

#[test]
fn json_is_a_teaching_error() {
    run(
        tempdir().expect("temporary directory").path(),
        &["edit", "--json"],
    )
    .code(2)
    .stderr(
        predicate::str::contains("not an output selector")
            .and(predicate::str::contains("--report")),
    );
}

#[test]
fn dry_run_reports_the_edit_and_writes_nothing() {
    let dir = prepared();
    let output = dir.path().join("out.cadir.json");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "w=30mm",
            "-o",
            "out.cadir.json",
            "--dry-run",
            "--report",
            "-",
        ],
    )
    .success();
    let report = report_on_stdout(&asserted);
    assert_eq!(report["command"], "edit");
    assert_eq!(report["status"], "ok");
    assert_eq!(report["dry_run"], true);
    assert!(report["edit"].is_object(), "{report}");
    assert!(report["export"].is_object(), "{report}");
    assert_eq!(
        report["planned_outputs"],
        cadmpeg_core::json!(["out.cadir.json"])
    );
    assert!(!output.exists());
}

#[cfg(feature = "step")]
#[test]
fn step_refuses_a_parameter_edit() {
    let dir = prepared();
    let output = dir.path().join("out.step");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "w=30mm",
            "-o",
            "out.step",
            "--report",
            "-",
        ],
    )
    .code(1)
    .stderr(predicate::str::contains(
        "step writes evaluated geometry only and cannot keep the edit of w",
    ));
    let report = report_on_stdout(&asserted);
    assert_eq!(report["refusal"]["code"], "edit_requires_history");
    assert!(!output.exists());
}

#[cfg(feature = "step")]
#[test]
fn step_writes_a_configuration_with_a_current_evaluation() {
    let dir = prepared();
    let output = dir.path().join("out.step");
    run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--config",
            "cfg_current",
            "-o",
            "out.step",
            "--report",
            "-",
        ],
    )
    .success();
    let bytes = fs::read(&output).expect("read the STEP output");
    assert!(!bytes.is_empty());
}

#[cfg(feature = "step")]
#[test]
fn step_refuses_a_configuration_that_leaves_a_state_stale() {
    let dir = prepared();
    let output = dir.path().join("out.step");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--config",
            "cfg_stale",
            "-o",
            "out.step",
            "--report",
            "-",
        ],
    )
    .code(1)
    .stderr(predicate::str::contains("export:evaluation.stale"));
    let report = report_on_stdout(&asserted);
    assert_eq!(report["refusal"]["code"], "strict_export_rejected");
    assert!(!output.exists());
}

#[cfg(feature = "f3d")]
#[test]
fn f3d_refuses_a_parameter_edit() {
    let dir = prepared();
    let output = dir.path().join("out.f3d");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "w=30mm",
            "-o",
            "out.f3d",
            "--report",
            "-",
        ],
    )
    .code(1)
    .stderr(predicate::str::contains(
        "f3d output is not verified to rebuild the edit of w",
    ));
    let report = report_on_stdout(&asserted);
    assert_eq!(report["refusal"]["code"], "edit_target_unverified");
    assert!(!output.exists());
}

#[cfg(feature = "f3d")]
#[test]
fn f3d_refuses_a_configuration_edit() {
    let dir = prepared();
    let output = dir.path().join("out.f3d");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--config",
            "cfg2",
            "-o",
            "out.f3d",
            "--report",
            "-",
        ],
    )
    .code(1)
    .stderr(predicate::str::contains(
        "f3d output is not verified to rebuild the switch to configuration cfg2",
    ));
    let report = report_on_stdout(&asserted);
    assert_eq!(report["refusal"]["code"], "edit_target_unverified");
    assert!(!output.exists());
}

fn selector_cube() -> CadIr {
    let json = parametric_cube()
        .to_canonical_json()
        .expect("canonical json")
        .replace("test:edit:parameter#w", "test:edit:parameter#length");
    let mut document = CadIr::read(json.as_bytes(), &ReadOptions::default())
        .expect("read the renamed cube")
        .without_sidecar()
        .0;
    for parameter in &mut document.design.parameters {
        if parameter.id.as_str().ends_with("#length") {
            parameter.name = NonBlankString::new("length".to_owned());
        }
    }
    let scope = document.design.scopes[0].definition.clone();
    for (id, name, text, value) in [
        ("test:s:parameter#p1", "w", "20[mm]", 20.0),
        ("test:s:parameter#raw", "offset", "1[mm]", 1.0),
        ("test:s:parameter#width", "width", "10[mm]", 10.0),
        ("test:s:parameter#inner_width", "inner_width", "4[mm]", 4.0),
    ] {
        document.design.parameters.push(parameter(
            identity(id),
            &scope,
            name,
            ParameterDefinition::Expression(expression(text, &[])),
            value,
        ));
    }
    document.finalize();
    document
}

fn stale_active_cube() -> CadIr {
    let mut document = parametric_cube();
    let stale: ConfigurationId = identity("test:edit:configuration#cfg_stale");
    document.design.scopes[0].active_configuration = Some(stale);
    document.design.scopes[0].current[0].status = EvaluationStatus::Stale;
    document.finalize();
    document
}

fn parameter_override_cube() -> CadIr {
    let mut document = parametric_cube();
    let width = document
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "w")
        })
        .expect("width parameter")
        .id
        .clone();
    let configuration = document
        .design
        .configurations
        .iter_mut()
        .find(|configuration| configuration.id.as_str().ends_with("#cfg2"))
        .expect("cfg2");
    configuration.overrides.parameters.insert(
        width,
        ParameterOverride {
            expression: None,
            value: Some(ParameterValue::Number(real(99.0))),
        },
    );
    document.finalize();
    document
}

#[test]
fn set_by_name_edits_w_when_another_id_ends_in_w() {
    let dir = tempdir().expect("temporary directory");
    fixture(dir.path(), "input.cadir.json", &selector_cube());
    let output = dir.path().join("out.cadir.json");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "w=99mm",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ],
    )
    .success();
    let report = report_on_stdout(&asserted);
    let applied = entry(&report["edit"]["applied_edits"], "parameter", "#p1");
    assert_eq!(number(&applied["new_value"]["value"]), 99.0);
    let document = read_output(&output);
    assert_eq!(cached_number(&document, "w"), 99.0);
    assert_eq!(cached_number(&document, "offset"), 1.0);
}

#[test]
fn set_by_name_edits_width_when_inner_width_shares_the_suffix() {
    let dir = tempdir().expect("temporary directory");
    fixture(dir.path(), "input.cadir.json", &selector_cube());
    let output = dir.path().join("out.cadir.json");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "width=99mm",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ],
    )
    .success();
    let report = report_on_stdout(&asserted);
    let applied = entry(&report["edit"]["applied_edits"], "parameter", "#width");
    assert!(
        applied["parameter"]
            .as_str()
            .is_some_and(|id| id.ends_with("#width") && !id.ends_with("#inner_width")),
        "{applied}"
    );
    assert_eq!(number(&applied["new_value"]["value"]), 99.0);
    let document = read_output(&output);
    assert_eq!(cached_number(&document, "width"), 99.0);
    assert_eq!(cached_number(&document, "inner_width"), 4.0);
}

#[test]
fn an_empty_config_and_scope_are_rejected() {
    let dir = prepared();
    let output = dir.path().join("out.cadir.json");
    run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--config",
            "",
            "-o",
            "out.cadir.json",
        ],
    )
    .code(2)
    .stderr(predicate::str::contains("is empty"));
    run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--config",
            "cfg2",
            "--scope",
            "",
            "-o",
            "out.cadir.json",
        ],
    )
    .code(2)
    .stderr(predicate::str::contains("is empty"));
    assert!(!output.exists());
}

#[test]
fn a_repeated_set_of_one_parameter_is_rejected() {
    let dir = tempdir().expect("temporary directory");
    fixture(dir.path(), "input.cadir.json", &selector_cube());
    let output = dir.path().join("out.cadir.json");
    run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "p1=30mm",
            "--set",
            "p1=40mm",
            "-o",
            "out.cadir.json",
        ],
    )
    .code(2)
    .stderr(predicate::str::contains("duplicate --set target"));
    assert!(!output.exists());
}

#[test]
fn restoring_a_current_configuration_reports_no_invalidated_state() {
    let dir = tempdir().expect("temporary directory");
    fixture(dir.path(), "input.cadir.json", &stale_active_cube());
    let output = dir.path().join("out.cadir.json");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--config",
            "cfg_current",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ],
    )
    .success();
    let report = report_on_stdout(&asserted);
    assert!(
        report["edit"]["applied_edits"][0]["new_configuration"]
            .as_str()
            .is_some_and(|id| id.ends_with("#cfg_current")),
        "{report}"
    );
    assert_eq!(
        report["edit"]["invalidated_states"],
        cadmpeg_core::json!([])
    );
    let document = read_output(&output);
    assert_eq!(
        document.design.scopes[0].current[0].status,
        EvaluationStatus::Current
    );
}

#[test]
fn a_configuration_override_reports_the_parameter_and_its_feature() {
    let dir = tempdir().expect("temporary directory");
    fixture(dir.path(), "input.cadir.json", &parameter_override_cube());
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--config",
            "cfg2",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ],
    )
    .success();
    let report = report_on_stdout(&asserted);
    let width = entry(&report["edit"]["recomputed_parameters"], "parameter", "#w");
    assert_eq!(number(&width["old_value"]["value"]), 20.0);
    assert_eq!(number(&width["new_value"]["value"]), 99.0);
    let features = report["edit"]["affected_features"]
        .as_array()
        .expect("affected_features");
    assert!(
        features.iter().any(|feature| feature["id"]
            .as_str()
            .is_some_and(|id| id.ends_with("#width"))),
        "{features:?}"
    );
}

#[cfg(feature = "step")]
#[test]
fn step_refuses_a_parameter_edit_before_the_document_is_resolved() {
    let dir = tempdir().expect("temporary directory");
    fixture(
        dir.path(),
        "noparam.cadir.json",
        &unit_cube().expect("unit cube fixture is admitted"),
    );
    let output = dir.path().join("out.step");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "noparam.cadir.json",
            "--set",
            "w=30mm",
            "-o",
            "out.step",
            "--report",
            "-",
        ],
    )
    .code(1);
    let report = report_on_stdout(&asserted);
    assert_eq!(report["refusal"]["code"], "edit_requires_history");
    assert!(!output.exists());
}

#[cfg(feature = "step")]
#[test]
fn colliding_output_and_report_paths_are_rejected_before_target_refusal() {
    let dir = prepared();
    let same = dir.path().join("same.step");
    run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "w=30mm",
            "-o",
            "same.step",
            "--report",
            "same.step",
        ],
    )
    .code(2);
    assert!(!same.exists());
}

#[test]
fn set_reports_base_values_even_when_active_configuration_overrides_or_is_unstated() {
    let dir = tempdir().expect("temporary directory");
    let mut overridden = parameter_override_cube();
    let cfg2: ConfigurationId = identity("test:edit:configuration#cfg2");
    overridden.design.scopes[0].active_configuration = Some(cfg2.clone());
    overridden.finalize();
    fixture(dir.path(), "overridden.cadir.json", &overridden);
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "overridden.cadir.json",
            "--set",
            "w=30mm",
            "-o",
            "out1.cadir.json",
            "--report",
            "-",
        ],
    )
    .success();
    let report = report_on_stdout(&asserted);
    let applied = entry(&report["edit"]["applied_edits"], "parameter", "#w");
    assert_eq!(number(&applied["old_value"]["value"]), 20.0);
    assert_eq!(number(&applied["new_value"]["value"]), 30.0);

    let mut unstated = parametric_cube();
    unstated
        .design
        .configurations
        .iter_mut()
        .find(|cfg| cfg.id == cfg2)
        .expect("cfg2")
        .unstated = Some(Unstated::Members);
    unstated.design.scopes[0].active_configuration = Some(cfg2);
    unstated.finalize();
    fixture(dir.path(), "unstated.cadir.json", &unstated);
    run(
        dir.path(),
        &[
            "edit",
            "unstated.cadir.json",
            "--set",
            "w=30mm",
            "-o",
            "out2.cadir.json",
            "--report",
            "-",
        ],
    )
    .success();
}

#[test]
fn config_from_none_reports_newly_suppressed_features_in_affected_features() {
    let dir = tempdir().expect("temporary directory");
    let mut document = parametric_cube();
    let feature: FeatureId = identity("test:edit:feature#width");
    let cfg2: ConfigurationId = identity("test:edit:configuration#cfg2");
    document.design.scopes[0].active_configuration = None;
    document
        .design
        .configurations
        .iter_mut()
        .find(|cfg| cfg.id == cfg2)
        .expect("cfg2")
        .overrides
        .features
        .insert(
            feature,
            FeatureStateOverride {
                suppressed: Some(true),
                definition: None,
            },
        );
    document.finalize();
    fixture(dir.path(), "none_active.cadir.json", &document);
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "none_active.cadir.json",
            "--config",
            "cfg2",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ],
    )
    .success();
    let report = report_on_stdout(&asserted);
    let features = report["edit"]["affected_features"]
        .as_array()
        .expect("affected_features");
    assert!(
        features.iter().any(|feature| feature["id"]
            .as_str()
            .is_some_and(|id| id.ends_with("#width"))),
        "{features:?}"
    );
}

#[test]
fn set_reports_the_configuration_override_it_removes() {
    let dir = tempdir().expect("temporary directory");
    fixture(dir.path(), "input.cadir.json", &parameter_override_cube());
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "w=30mm",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ],
    )
    .success()
    .stderr(predicate::str::contains(
        "warning: edit: removed the override of w in configuration",
    ));
    let report = report_on_stdout(&asserted);
    let removed = entry(&report["edit"]["removed_overrides"], "id", "#cfg2");
    assert_eq!(removed["holder"], "configuration");
    assert_eq!(removed["name"], "w");
    assert_eq!(number(&removed["old_value"]["value"]), 99.0);
    assert_eq!(removed["old_value"]["unit"], "mm");
}

#[test]
fn an_operational_edit_failure_writes_a_failed_report() {
    let dir = prepared();
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "nope=1mm",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ],
    )
    .code(2);
    let report = report_on_stdout(&asserted);
    assert_eq!(report["command"], "edit");
    assert_eq!(report["status"], "failed");
    assert_eq!(report["refusal"], serde_json::Value::Null);
    assert!(
        report["error"]
            .as_str()
            .is_some_and(|error| error.contains("no parameter matches \"nope\" (--set)")),
        "{report}"
    );
    assert!(!dir.path().join("out.cadir.json").exists());
}

#[test]
fn scope_with_set_is_rejected() {
    let dir = prepared();
    run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "w=30mm",
            "--scope",
            "nonsense",
            "-o",
            "out.cadir.json",
        ],
    )
    .code(2)
    .stderr(predicate::str::contains("cannot be used with"));
    assert!(!dir.path().join("out.cadir.json").exists());
}

#[test]
fn an_expression_value_names_the_unit_it_does_not_know() {
    let dir = prepared();
    run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "w=2*w",
            "-o",
            "out.cadir.json",
        ],
    )
    .code(2)
    .stderr(
        predicate::str::contains("--set w=2*w: \"*w\" is not a unit")
            .and(predicate::str::contains("--set takes no expression")),
    );
}

#[test]
fn edit_takes_the_write_policy_flags_of_convert() {
    let dir = prepared();
    let asserted = run(
        dir.path(),
        &[
            "edit",
            "input.cadir.json",
            "--set",
            "w=30mm",
            "-o",
            "out.cadir.json",
            "--reject-errors",
            "--reject-empty",
            "--reject-lossy=decode",
            "--missing-states",
            "history-true",
            "--geometry-findings",
            "--dry-run",
            "--report",
            "-",
        ],
    )
    .success();
    let report = report_on_stdout(&asserted);
    assert_eq!(report["status"], "ok");
    assert_eq!(report["dry_run"], true);
    assert!(!dir.path().join("out.cadir.json").exists());
}

#[cfg(feature = "f3d")]
fn corpus(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/f3d")
        .join(name)
}

/// `neg` is -6 mm in `extrude_sign_user_parameter.f3d`, and `d4` is the
/// expression `neg`.
#[cfg(feature = "f3d")]
#[test]
fn set_on_a_corpus_parameter_reports_names_units_and_the_dependent_parameter() {
    let dir = tempdir().expect("temporary directory");
    let input = corpus("extrude_sign_user_parameter.f3d");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            input.to_str().expect("corpus path is UTF-8"),
            "--set",
            "neg=-8mm",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ],
    )
    .success()
    .stderr(predicate::str::contains("edit: neg -6 mm -> -8 mm"));
    let report = report_on_stdout(&asserted);
    let applied = &report["edit"]["applied_edits"][0];
    assert_eq!(applied["name"], "neg");
    assert_eq!(applied["changed"], true);
    assert!((number(&applied["old_value"]["value"]) + 6.0).abs() < 1e-9);
    assert_eq!(applied["old_value"]["unit"], "mm");
    assert!((number(&applied["new_value"]["value"]) + 8.0).abs() < 1e-9);
    assert_eq!(applied["new_value"]["unit"], "mm");
    let recomputed = report["edit"]["recomputed_parameters"]
        .as_array()
        .expect("recomputed_parameters");
    assert_eq!(recomputed.len(), 1, "{recomputed:?}");
    assert_eq!(recomputed[0]["name"], "d4");
    assert!((number(&recomputed[0]["new_value"]["value"]) + 8.0).abs() < 1e-9);
    assert_eq!(
        report["edit"]["cleared_parameters"],
        cadmpeg_core::json!([])
    );
    assert!(
        report["edit"]["affected_features"]
            .as_array()
            .is_some_and(|features| !features.is_empty()),
        "{report}"
    );
}

/// `d9` is 3 mm in `join_absorbs_new_body.f3d`.
#[cfg(feature = "f3d")]
#[test]
fn set_to_the_current_value_changes_nothing() {
    let dir = tempdir().expect("temporary directory");
    let input = corpus("join_absorbs_new_body.f3d");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            input.to_str().expect("corpus path is UTF-8"),
            "--set",
            "d9=3mm",
            "-o",
            "out.cadir.json",
            "--report",
            "-",
        ],
    )
    .success()
    .stderr(predicate::str::contains(
        "edit: d9 is already 3 mm; nothing changed",
    ));
    let report = report_on_stdout(&asserted);
    let applied = &report["edit"]["applied_edits"][0];
    assert_eq!(applied["changed"], false);
    assert_eq!(report["edit"]["affected_features"], cadmpeg_core::json!([]));
    assert_eq!(
        report["edit"]["invalidated_states"],
        cadmpeg_core::json!([])
    );
    let document = read_output(&dir.path().join("out.cadir.json"));
    assert!(document
        .design
        .scopes
        .iter()
        .flat_map(|scope| &scope.current)
        .all(|state| state.status == EvaluationStatus::Current));
}

/// A bare number on the length `d9` names the parameter, its kind, and a
/// value with a unit.
#[cfg(feature = "f3d")]
#[test]
fn a_kind_mismatch_on_a_corpus_parameter_is_in_user_terms() {
    let dir = tempdir().expect("temporary directory");
    let input = corpus("join_absorbs_new_body.f3d");
    let asserted = run(
        dir.path(),
        &[
            "edit",
            input.to_str().expect("corpus path is UTF-8"),
            "--set",
            "d9=4",
            "-o",
            "out.cadir.json",
        ],
    )
    .code(1)
    .stderr(predicate::str::contains(
        "--set d9=4: d9 has the kind length; pass a number with a unit of that quantity, such as 4mm",
    ));
    let stderr = String::from_utf8_lossy(&asserted.get_output().stderr);
    assert!(!stderr.contains("Quantity {"), "{stderr}");
}

/// The f3d writer is not verified for cache-free edit reopen, so a CADIR
/// that `edit` wrote from an f3d does not reach f3d through `convert`.
#[cfg(feature = "f3d")]
#[test]
fn convert_refuses_an_edited_cadir_to_an_unverified_target() {
    let dir = tempdir().expect("temporary directory");
    let input = corpus("extrude_sign_user_parameter.f3d");
    run(
        dir.path(),
        &[
            "edit",
            input.to_str().expect("corpus path is UTF-8"),
            "--set",
            "neg=-8mm",
            "-o",
            "edited.cadir.json",
        ],
    )
    .success();
    let asserted = run(
        dir.path(),
        &[
            "convert",
            "edited.cadir.json",
            "-o",
            "back.f3d",
            "--report",
            "-",
        ],
    )
    .code(1)
    .stderr(predicate::str::contains(
        "f3d output is not verified to rebuild the edit the input holds since its decode",
    ));
    let report = report_on_stdout(&asserted);
    assert_eq!(report["status"], "refused");
    assert_eq!(report["refusal"]["code"], "edit_target_unverified");
    assert!(!dir.path().join("back.f3d").exists());
    run(
        dir.path(),
        &["convert", "edited.cadir.json", "-o", "back.cadir.json"],
    )
    .success();
}

/// An unedited dump of the same file still converts back to f3d.
#[cfg(feature = "f3d")]
#[test]
fn convert_writes_an_unedited_cadir_to_f3d() {
    let dir = tempdir().expect("temporary directory");
    let input = corpus("extrude_sign_user_parameter.f3d");
    run(
        dir.path(),
        &[
            "convert",
            input.to_str().expect("corpus path is UTF-8"),
            "-o",
            "plain.cadir.json",
        ],
    )
    .success();
    run(
        dir.path(),
        &["convert", "plain.cadir.json", "-o", "back.f3d"],
    )
    .success();
    assert!(dir.path().join("back.f3d").exists());
}

#[cfg(all(feature = "f3d", feature = "step"))]
#[test]
fn step_refusal_names_the_target_and_the_parameter() {
    let dir = tempdir().expect("temporary directory");
    let input = corpus("join_absorbs_new_body.f3d");
    run(
        dir.path(),
        &[
            "edit",
            input.to_str().expect("corpus path is UTF-8"),
            "--set",
            "d9=4mm",
            "-o",
            "out.step",
        ],
    )
    .code(1)
    .stderr(predicate::str::contains(
        "step writes evaluated geometry only and cannot keep the edit of d9",
    ));
    assert!(!dir.path().join("out.step").exists());
}

#[test]
fn edit_without_a_change_names_one_missing_choice() {
    let output = Command::cargo_bin("cadmpeg")
        .unwrap()
        .args(["edit", "input.cadir.json", "--scope", "cfg2"])
        .output()
        .expect("cadmpeg runs");
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--set <PARAM=VALUE>|--config <ID>"),
        "{stderr}"
    );
    assert!(stderr.contains("<FILE>"), "{stderr}");
}
