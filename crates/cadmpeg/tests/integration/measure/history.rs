// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg measure` over a stored evaluation and a configuration.
//!
//! A 10 mm cube has volume 1000 mm³. Stretching its x extent to 20 mm and
//! 30 mm gives volumes 2000 mm³ and 3000 mm³.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::configuration::{
    DesignConfiguration, FeatureStateOverride, OccurrenceOverride, Overrides,
};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::evaluation::{
    CurrentState, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId, EvaluationId, FeatureId};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::topology::EdgeCarrier;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;
use serde_json::Value;

const SCOPE: &str = "test:measure:product-definition#block";
const BRACKET: &str = "test:measure:product-definition#bracket";
const STEP1: &str = "test:measure:evaluation#step1";
const DELTA: &str = "test:measure:evaluation#delta";
const WIDE: &str = "test:measure:configuration#wide";
const STALE: &str = "test:measure:configuration#stale";
const BLOCK_WIDE: &str = "test:measure:configuration#block";
const BRACKET_WIDE: &str = "test:measure:configuration#bracket";
const CUBE_X: f64 = 10.0;

struct Ran {
    code: i32,
    stdout: String,
    stderr: String,
}

fn id<T>(kind: &str, key: &str) -> T
where
    T: TryFrom<String>,
    T::Error: std::fmt::Debug,
{
    T::try_from(format!("test:measure:{kind}#{key}")).expect("id")
}

fn run(args: &[&str]) -> Ran {
    let output = super::cadmpeg()
        .arg("measure")
        .args(args)
        .output()
        .expect("run measure");
    Ran {
        code: output.status.code().expect("status"),
        stdout: String::from_utf8(output.stdout).expect("stdout"),
        stderr: String::from_utf8(output.stderr).expect("stderr"),
    }
}

fn json_at(ran: &Ran) -> Value {
    json::from_slice(ran.stdout.as_bytes()).expect("json")
}

fn assert_volume(report: &Value, expected: f64) {
    super::assert_measured(&super::only_body(report)["volume"], expected, 1.0);
}

fn assert_state(report: &Value, kind: &str, id: &str, scope: &str, status: &str) {
    let state = &report["measure"]["state"];
    assert_eq!(state["kind"], kind, "{state}");
    assert_eq!(state["id"], id);
    assert_eq!(state["scope"], scope);
    assert_eq!(state["status"], status);
}

fn save(dir: &Path, name: &str, mut ir: CadIr) -> PathBuf {
    ir.finalize();
    let path = dir.join(name);
    std::fs::write(&path, ir.to_canonical_json().expect("cadir")).expect("write");
    path
}

fn part_cube() -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.product_definitions.clear();
    let mut part = ProductDefinition::new(id("product-definition", "block"), Storage::Embedded);
    part.label = Some("Block".to_owned());
    part.kind = Some(ProductDefinitionKind::Part);
    part.bodies = vec![body];
    ir.model.product_definitions.push(part);
    cadmpeg_ir::examples::add_document_root(&mut ir);
    ir
}

fn stretch_x(topology: &mut Topology, to: f64) {
    for point in &mut topology.points {
        let position = point.position().get();
        if position.x == CUBE_X {
            let moved =
                FinitePoint3::new(Point3::new(to, position.y, position.z)).expect("finite point");
            point.set_position(moved);
        }
    }
    for curve in &mut topology.curves {
        let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &curve.geometry else {
            continue;
        };
        let origin = line.origin().get();
        if origin.x != CUBE_X {
            continue;
        }
        let moved = FinitePoint3::new(Point3::new(to, origin.y, origin.z)).expect("finite origin");
        let direction = line.direction();
        curve.geometry =
            CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(moved, direction)));
    }
    for surface in &mut topology.surfaces {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
            continue;
        };
        let origin = plane.origin().get();
        if origin.x != CUBE_X {
            continue;
        }
        let moved = FinitePoint3::new(Point3::new(to, origin.y, origin.z)).expect("finite origin");
        let frame = *plane.frame();
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::new(moved, frame),
        ));
    }
    let mut ranges = Vec::new();
    for (index, edge) in topology.edges.iter().enumerate() {
        let Some(range) = edge.carrier.param_range() else {
            continue;
        };
        let Some(curve_id) = edge.carrier.curve() else {
            continue;
        };
        let Some(curve) = topology.curves.iter().find(|curve| &curve.id == curve_id) else {
            continue;
        };
        let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &curve.geometry else {
            continue;
        };
        if line.direction().as_raw().x.abs() <= 0.9 {
            continue;
        }
        let ends = range.get();
        ranges.push((index, curve_id.clone(), [ends[0], ends[1] + (to - CUBE_X)]));
    }
    for (index, curve, range) in ranges {
        topology.edges[index].carrier =
            EdgeCarrier::new(Some(curve), Some(range)).expect("ordered parameter range");
    }
    topology.finalize();
}

fn feature(key: &str) -> Feature {
    Feature {
        id: id::<FeatureId>("feature", key),
        name: Some(key.to_owned()),
        suppressed: None,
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

fn timeline(key: &str, feature_key: &str) -> Container {
    timeline_of(key, &[feature_key])
}

fn timeline_of(key: &str, features: &[&str]) -> Container {
    Container::Ordered {
        name: None,
        id: id::<ContainerId>("container", key),
        kind: OrderedKind::Timeline,
        members: features
            .iter()
            .map(|feature| Member::Feature(id("feature", feature)))
            .collect(),
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    }
}

fn after(feature_key: &str) -> Position {
    Position::After(Member::Feature(id("feature", feature_key)))
}

fn scope_of(
    definition: ProductDefinitionId,
    container: &str,
    active: Option<ConfigurationId>,
    bodies: Vec<BodyId>,
    status: EvaluationStatus,
    feature_key: &str,
) -> DesignScope {
    DesignScope {
        definition,
        roots: vec![id("container", container)],
        active_configuration: active,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: vec![CurrentState {
            at: after(feature_key),
            bodies,
            poses: BTreeMap::new(),
            status,
            native_ref: None,
        }],
        unproduced: BTreeSet::new(),
        unstated: None,
    }
}

fn configuration(key: &str, scope: &ProductDefinitionId, name: &str) -> DesignConfiguration {
    DesignConfiguration {
        id: id("configuration", key),
        scope: scope.clone(),
        name: NonBlankString::new(name),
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

fn full_content(records: Topology) -> StateContent {
    StateContent {
        base: StateBase::Empty,
        delta: StateDelta {
            records,
            ..StateDelta::default()
        },
    }
}

fn evaluation(
    key: &str,
    scope: &ProductDefinitionId,
    configuration: Option<ConfigurationId>,
    feature_key: &str,
    content: Option<StateContent>,
    status: EvaluationStatus,
) -> Evaluation {
    Evaluation {
        id: id("evaluation", key),
        scope: scope.clone(),
        configuration,
        of: Evaluated::State(after(feature_key)),
        status,
        content,
        native_ref: None,
    }
}

fn stepped() -> CadIr {
    let mut ir = part_cube();
    let scope: ProductDefinitionId = id("product-definition", "block");
    let body = ir.geometry.bodies[0].id.clone();
    let cube = ir.geometry.clone();
    let mut box20 = cube.clone();
    stretch_x(&mut box20, 20.0);
    let mut box30 = cube.clone();
    stretch_x(&mut box30, 30.0);
    ir.geometry = box20;
    ir.design.features.push(feature("extrude"));
    ir.design.containers.push(timeline("timeline", "extrude"));
    ir.design.scopes.push(scope_of(
        scope.clone(),
        "timeline",
        None,
        vec![body],
        EvaluationStatus::Current,
        "extrude",
    ));
    ir.design.evaluations.push(evaluation(
        "step1",
        &scope,
        None,
        "extrude",
        Some(full_content(cube.clone())),
        EvaluationStatus::Current,
    ));
    ir.design.evaluations.push(evaluation(
        "delta",
        &scope,
        None,
        "extrude",
        Some(StateContent {
            base: StateBase::Evaluation(id::<EvaluationId>("evaluation", "step1")),
            delta: StateDelta::between_topologies(&box30, &cube),
        }),
        EvaluationStatus::Current,
    ));
    for key in ["left", "right"] {
        ir.design.evaluations.push(evaluation(
            key,
            &scope,
            None,
            "extrude",
            Some(full_content(cube.clone())),
            EvaluationStatus::Current,
        ));
    }
    ir
}

fn configured() -> CadIr {
    let mut ir = part_cube();
    let scope: ProductDefinitionId = id("product-definition", "block");
    let body = ir.geometry.bodies[0].id.clone();
    let mut wide = ir.geometry.clone();
    stretch_x(&mut wide, 30.0);
    ir.design.features.push(feature("extrude"));
    ir.design.containers.push(timeline("timeline", "extrude"));
    ir.design.scopes.push(scope_of(
        scope.clone(),
        "timeline",
        Some(id("configuration", "base")),
        vec![body],
        EvaluationStatus::Current,
        "extrude",
    ));
    for (key, name) in [
        ("base", "Base"),
        ("wide", "ConfigB"),
        ("stale", "ConfigStale"),
    ] {
        ir.design
            .configurations
            .push(configuration(key, &scope, name));
    }
    ir.design.evaluations.push(evaluation(
        "wide",
        &scope,
        Some(id("configuration", "wide")),
        "extrude",
        Some(full_content(wide)),
        EvaluationStatus::Current,
    ));
    ir
}

fn two_scopes() -> CadIr {
    let mut ir = part_cube();
    let block: ProductDefinitionId = id("product-definition", "block");
    let bracket: ProductDefinitionId = id("product-definition", "bracket");
    let body = ir.geometry.bodies[0].id.clone();
    let mut bracket_part = ProductDefinition::new(bracket.clone(), Storage::Embedded);
    bracket_part.label = Some("Bracket".to_owned());
    ir.model.product_definitions.push(bracket_part);
    ir.design.features.push(feature("block"));
    ir.design.features.push(feature("bracket"));
    ir.design.containers.push(timeline("block", "block"));
    ir.design.containers.push(timeline("bracket", "bracket"));
    ir.design.scopes.push(scope_of(
        block.clone(),
        "block",
        Some(id("configuration", "block")),
        vec![body],
        EvaluationStatus::Current,
        "block",
    ));
    ir.design.scopes.push(scope_of(
        bracket.clone(),
        "bracket",
        Some(id("configuration", "bracket")),
        Vec::new(),
        EvaluationStatus::Current,
        "bracket",
    ));
    ir.design
        .configurations
        .push(configuration("block", &block, "Wide"));
    ir.design
        .configurations
        .push(configuration("bracket", &bracket, "Wide"));
    ir
}

fn scoped(status: EvaluationStatus) -> CadIr {
    let mut ir = part_cube();
    let scope: ProductDefinitionId = id("product-definition", "block");
    let body = ir.geometry.bodies[0].id.clone();
    ir.design.features.push(feature("extrude"));
    ir.design.containers.push(timeline("timeline", "extrude"));
    ir.design.scopes.push(scope_of(
        scope,
        "timeline",
        None,
        vec![body],
        status,
        "extrude",
    ));
    ir
}

fn file(name: &str, ir: CadIr) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = save(dir.path(), name, ir);
    let text = path.to_str().expect("utf-8 path").to_owned();
    (dir, text)
}

#[test]
fn an_earlier_evaluation_measures_that_state() {
    let (_dir, path) = file("stepped.cadir.json", stepped());
    let current = run(&[&path, "--json"]);
    assert_eq!(current.code, 0, "{}", current.stderr);
    assert!(current.stderr.is_empty(), "{}", current.stderr);
    let current = json_at(&current);
    assert_volume(&current, 2000.0);
    assert!(current["measure"].get("state").is_none(), "{current}");

    let step1 = run(&[&path, "--evaluation", "step1", "--json"]);
    assert_eq!(step1.code, 0, "{}", step1.stderr);
    assert!(step1.stderr.is_empty(), "{}", step1.stderr);
    let step1 = json_at(&step1);
    assert_volume(&step1, 1000.0);
    assert_state(&step1, "evaluation", STEP1, SCOPE, "current");

    let text = run(&[&path, "--evaluation", STEP1]);
    assert_eq!(text.code, 0, "{}", text.stderr);
    assert_eq!(
        text.stdout.lines().next(),
        Some(format!(
            "state: evaluation {STEP1} at after:test:measure:feature#extrude (current)"
        ))
        .as_deref()
    );

    let tsv = run(&[&path, "--evaluation", "step1", "--tsv"]);
    assert_eq!(tsv.code, 0, "{}", tsv.stderr);
    assert!(!tsv.stdout.contains("state:"), "{}", tsv.stdout);
    let mut lines = tsv.stdout.lines();
    let header: Vec<&str> = lines.next().expect("header").split('\t').collect();
    let row: Vec<&str> = lines.next().expect("row").split('\t').collect();
    let column = header
        .iter()
        .position(|name| *name == "volume_mm3")
        .expect("volume column");
    let volume: f64 = row[column].parse().expect("volume");
    assert!(
        (volume - 1000.0).abs() < 1.0e-3,
        "tsv volume {volume} is not the step-1 cube"
    );
}

#[test]
fn a_delta_evaluation_composes_its_base() {
    let (_dir, path) = file("delta.cadir.json", stepped());
    let ran = run(&[&path, "--evaluation", "delta", "--json"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(ran.stderr.is_empty(), "{}", ran.stderr);
    let report = json_at(&ran);
    assert_volume(&report, 3000.0);
    assert_state(&report, "evaluation", DELTA, SCOPE, "current");
}

#[test]
fn a_stored_configuration_measures_its_geometry() {
    let (_dir, path) = file("configured.cadir.json", configured());
    let ran = run(&[&path, "--config", "ConfigB", "--json"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(!ran.stderr.contains("warning:"), "{}", ran.stderr);
    let report = json_at(&ran);
    assert_volume(&report, 3000.0);
    assert_state(&report, "configuration", WIDE, SCOPE, "current");
}

#[test]
fn a_configuration_without_a_stored_state_is_stale() {
    let (_dir, path) = file("stale-config.cadir.json", configured());
    let kept = run(&[&path, "--config", "ConfigStale", "--json"]);
    assert_eq!(kept.code, 0, "{}", kept.stderr);
    assert!(
        kept.stderr.contains(&format!(
            "warning: measured state {STALE} has status stale; geometry may not reflect the selected state"
        )),
        "{}",
        kept.stderr
    );
    let report = json_at(&kept);
    assert_volume(&report, 1000.0);
    assert_state(&report, "configuration", STALE, SCOPE, "stale");

    let refused = run(&[&path, "--config", "ConfigStale", "--reject-stale", "--json"]);
    assert_eq!(refused.code, 1, "{}", refused.stderr);
    let report = json_at(&refused);
    assert_eq!(report["status"], "refused", "{report}");
    assert_eq!(report["refusal"]["code"], "stale_state_rejected");
    assert_eq!(
        report["refusal"]["message"],
        format!("the measured state {STALE} has status stale")
    );
}

#[test]
fn reject_stale_reads_the_current_states() {
    let (_current_dir, current) = file("current.cadir.json", scoped(EvaluationStatus::Current));
    let accepted = run(&[&current, "--reject-stale", "--json"]);
    assert_eq!(accepted.code, 0, "{}", accepted.stderr);
    let accepted = json_at(&accepted);
    assert_volume(&accepted, 1000.0);
    assert!(accepted["measure"].get("state").is_none(), "{accepted}");

    let (_stale_dir, stale) = file("stale.cadir.json", scoped(EvaluationStatus::Stale));
    let refused = run(&[&stale, "--reject-stale", "--json"]);
    assert_eq!(refused.code, 1, "{}", refused.stderr);
    let refused = json_at(&refused);
    assert_eq!(refused["status"], "refused", "{refused}");
    assert_eq!(refused["refusal"]["code"], "stale_state_rejected");
    assert_eq!(
        refused["refusal"]["message"],
        format!("current state of {SCOPE} has status stale")
    );

    let (_plain_dir, plain) = file(
        "plain.cadir.json",
        cadmpeg_ir::examples::unit_cube().expect("unit cube"),
    );
    let plain = run(&[&plain, "--reject-stale", "--json"]);
    assert_eq!(plain.code, 0, "{}", plain.stderr);
    assert!(json_at(&plain)["measure"].get("state").is_none());
}

#[test]
fn selectors_reject_empty_unknown_and_ambiguous_ids() {
    let (_dir, path) = file("selectors.cadir.json", stepped());
    let empty = run(&[&path, "--evaluation", ""]);
    assert_eq!(empty.code, 2, "{}", empty.stderr);
    assert!(
        empty.stderr.contains("no evaluation matches \"\""),
        "{}",
        empty.stderr
    );
    let missing = run(&[&path, "--evaluation", "missing"]);
    assert_eq!(missing.code, 2, "{}", missing.stderr);
    assert!(
        missing.stderr.contains("no evaluation matches \"missing\""),
        "{}",
        missing.stderr
    );
    let ambiguous = run(&[&path, "--evaluation", "t"]);
    assert_eq!(ambiguous.code, 2, "{}", ambiguous.stderr);
    assert!(
        ambiguous.stderr.contains("ambiguous evaluation \"t\""),
        "{}",
        ambiguous.stderr
    );
    assert!(ambiguous.stderr.contains("#left"), "{}", ambiguous.stderr);
    assert!(ambiguous.stderr.contains("#right"), "{}", ambiguous.stderr);

    let left = run(&[&path, "--evaluation", "left", "--json"]);
    assert_eq!(left.code, 0, "{}", left.stderr);
    assert_volume(&json_at(&left), 1000.0);

    let conflict = run(&[
        "missing.cadir.json",
        "--evaluation",
        "step1",
        "--config",
        "Base",
    ]);
    assert_eq!(conflict.code, 2, "{}", conflict.stderr);
    assert!(
        conflict.stderr.contains("cannot be used with"),
        "{}",
        conflict.stderr
    );
    let scope_alone = run(&["missing.cadir.json", "--scope", "Block"]);
    assert_eq!(scope_alone.code, 2, "{}", scope_alone.stderr);
    assert!(
        scope_alone.stderr.contains("config"),
        "{}",
        scope_alone.stderr
    );
}

#[test]
fn scope_selects_one_configuration_among_two_scopes() {
    let (_dir, path) = file("scopes.cadir.json", two_scopes());
    let ambiguous = run(&[&path, "--config", "Wide"]);
    assert_eq!(ambiguous.code, 2, "{}", ambiguous.stderr);
    assert!(
        ambiguous
            .stderr
            .contains("ambiguous configuration \"Wide\""),
        "{}",
        ambiguous.stderr
    );
    let bracket = run(&[&path, "--config", "Wide", "--scope", "Bracket", "--json"]);
    assert_eq!(bracket.code, 0, "{}", bracket.stderr);
    assert!(!bracket.stderr.contains("warning:"), "{}", bracket.stderr);
    let report = json_at(&bracket);
    assert_volume(&report, 1000.0);
    assert_state(&report, "configuration", BRACKET_WIDE, BRACKET, "current");

    let block = run(&[&path, "--config", "Wide", "--scope", "block", "--json"]);
    assert_eq!(block.code, 0, "{}", block.stderr);
    assert_state(
        &json_at(&block),
        "configuration",
        BLOCK_WIDE,
        SCOPE,
        "current",
    );

    let empty_scope = run(&[&path, "--config", "Wide", "--scope", ""]);
    assert_eq!(empty_scope.code, 2, "{}", empty_scope.stderr);
    assert!(
        empty_scope.stderr.contains("no scope matches \"\""),
        "{}",
        empty_scope.stderr
    );
    let empty_config = run(&[&path, "--config", ""]);
    assert_eq!(empty_config.code, 2, "{}", empty_config.stderr);
    assert!(
        empty_config
            .stderr
            .contains("no configuration matches \"\""),
        "{}",
        empty_config.stderr
    );
}

#[test]
fn an_empty_current_state_reports_none() {
    let mut ir = part_cube();
    let scope: ProductDefinitionId = id("product-definition", "block");
    let body = ir.geometry.bodies[0].id.clone();
    ir.design.features.push(feature("extrude"));
    ir.design.containers.push(timeline("timeline", "extrude"));
    let mut design = scope_of(
        scope.clone(),
        "timeline",
        Some(id("configuration", "base")),
        Vec::new(),
        EvaluationStatus::Current,
        "extrude",
    );
    design.current.clear();
    design.unproduced.insert(body);
    ir.design.scopes.push(design);
    ir.design
        .configurations
        .push(configuration("base", &scope, "Base"));
    ir.design
        .configurations
        .push(configuration("other", &scope, "Other"));
    let (_dir, path) = file("empty-current.cadir.json", ir);
    let ran = run(&[&path, "--config", "Other", "--json"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(ran.stderr.contains("has status none"), "{}", ran.stderr);
    let report = json_at(&ran);
    assert_volume(&report, 1000.0);
    assert_state(
        &report,
        "configuration",
        "test:measure:configuration#other",
        SCOPE,
        "none",
    );
    let refused = run(&[&path, "--config", "Other", "--reject-stale", "--json"]);
    assert_eq!(refused.code, 1, "{}", refused.stderr);
    assert_eq!(json_at(&refused)["refusal"]["code"], "stale_state_rejected");
}

fn assert_centroid(body: &Value, expected: [f64; 3]) {
    let centroid = &body["centroid"];
    assert_eq!(centroid["status"], "measured", "{centroid}");
    let numeric = centroid["numeric_error"].as_f64().unwrap_or(0.0);
    for (axis, expected) in ["x", "y", "z"].into_iter().zip(expected) {
        let value = centroid["value"][axis].as_f64().expect("coordinate");
        let bound = numeric + 1.0e-4;
        assert!(
            (value - expected).abs() <= bound,
            "{axis}: {value} differs from {expected} by more than {bound}"
        );
    }
}

fn assert_chain(body: &Value, chain: &[&str]) {
    let listed: Vec<&str> = body["placement"]["chain"]
        .as_array()
        .expect("chain")
        .iter()
        .map(|step| step.as_str().expect("occurrence"))
        .collect();
    assert_eq!(listed, chain);
}

fn translation(x: f64) -> Transform {
    Transform::affine([
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("translation")
}

fn occurrence_path(occurrence: &OccurrenceId) -> OccurrencePath {
    OccurrencePath(vec![PathStep {
        occurrence: StepRef::Occurrence(occurrence.clone()),
        configuration: None,
    }])
}

fn own(ir: &mut CadIr, owner: &ProductDefinitionId, occurrence: Occurrence) {
    ir.model
        .product_definitions
        .iter_mut()
        .find(|definition| &definition.id == owner)
        .expect("owner")
        .occurrences
        .push(occurrence.id.clone());
    ir.model.occurrences.push(occurrence);
}

fn root_of(ir: &CadIr) -> ProductDefinitionId {
    ir.model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .expect("root")
        .id
        .clone()
}

fn shift_x(topology: &mut Topology, by: f64) {
    for point in &mut topology.points {
        let position = point.position().get();
        let moved = FinitePoint3::new(Point3::new(position.x + by, position.y, position.z))
            .expect("finite point");
        point.set_position(moved);
    }
    for curve in &mut topology.curves {
        let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &curve.geometry else {
            continue;
        };
        let origin = line.origin().get();
        let moved = FinitePoint3::new(Point3::new(origin.x + by, origin.y, origin.z))
            .expect("finite origin");
        let direction = line.direction();
        curve.geometry =
            CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(moved, direction)));
    }
    for surface in &mut topology.surfaces {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
            continue;
        };
        let origin = plane.origin().get();
        let moved = FinitePoint3::new(Point3::new(origin.x + by, origin.y, origin.z))
            .expect("finite origin");
        let frame = *plane.frame();
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::new(moved, frame),
        ));
    }
    topology.finalize();
}

fn refuse_stale(path: &str, config: &str, message: &str) {
    let refused = run(&[path, "--config", config, "--reject-stale", "--json"]);
    assert_eq!(refused.code, 1, "{}", refused.stderr);
    let report = json_at(&refused);
    assert_eq!(report["refusal"]["code"], "stale_state_rejected");
    assert_eq!(report["refusal"]["message"], message);
}

fn stale_active(features: &[&str], earlier: &[&str]) -> CadIr {
    let mut ir = part_cube();
    let scope: ProductDefinitionId = id("product-definition", "block");
    let body = ir.geometry.bodies[0].id.clone();
    let mut box20 = ir.geometry.clone();
    stretch_x(&mut box20, 20.0);
    for feature_key in features {
        ir.design.features.push(feature(feature_key));
    }
    ir.design.containers.push(timeline_of("timeline", features));
    ir.design.scopes.push(scope_of(
        scope.clone(),
        "timeline",
        Some(id("configuration", "base")),
        vec![body],
        EvaluationStatus::Stale,
        "f2",
    ));
    ir.design
        .configurations
        .push(configuration("base", &scope, "Base"));
    for feature_key in earlier {
        ir.design.evaluations.push(evaluation(
            feature_key,
            &scope,
            Some(id("configuration", "base")),
            feature_key,
            Some(full_content(box20.clone())),
            EvaluationStatus::Current,
        ));
    }
    ir
}

fn inactive_stale_final() -> CadIr {
    let mut ir = part_cube();
    let scope: ProductDefinitionId = id("product-definition", "block");
    let body = ir.geometry.bodies[0].id.clone();
    let cube = ir.geometry.clone();
    let mut box20 = cube.clone();
    stretch_x(&mut box20, 20.0);
    let mut box30 = cube;
    stretch_x(&mut box30, 30.0);
    ir.design.features.push(feature("f1"));
    ir.design.features.push(feature("f2"));
    ir.design
        .containers
        .push(timeline_of("timeline", &["f1", "f2"]));
    ir.design.scopes.push(scope_of(
        scope.clone(),
        "timeline",
        Some(id("configuration", "base")),
        vec![body],
        EvaluationStatus::Current,
        "f2",
    ));
    ir.design
        .configurations
        .push(configuration("base", &scope, "Base"));
    ir.design
        .configurations
        .push(configuration("wide", &scope, "ConfigB"));
    ir.design.evaluations.push(evaluation(
        "f1",
        &scope,
        Some(id("configuration", "wide")),
        "f1",
        Some(full_content(box20)),
        EvaluationStatus::Current,
    ));
    ir.design.evaluations.push(evaluation(
        "f2",
        &scope,
        Some(id("configuration", "wide")),
        "f2",
        Some(full_content(box30)),
        EvaluationStatus::Stale,
    ));
    ir
}

fn content_less(status: EvaluationStatus) -> CadIr {
    let mut ir = configured();
    let scope: ProductDefinitionId = id("product-definition", "block");
    ir.design.evaluations.clear();
    ir.design.evaluations.push(evaluation(
        "wide",
        &scope,
        Some(id("configuration", "wide")),
        "extrude",
        None,
        status,
    ));
    ir
}

fn placed_cube() -> (CadIr, ProductDefinitionId, OccurrenceId) {
    let mut ir = part_cube();
    let root = root_of(&ir);
    let part: ProductDefinitionId = id("product-definition", "block");
    let occurrence: OccurrenceId = id("occurrence", "part");
    let body = ir.geometry.bodies[0].id.clone();
    own(
        &mut ir,
        &root,
        Occurrence::new(occurrence.clone(), part, None),
    );
    ir.design.features.push(feature("extrude"));
    ir.design.containers.push(timeline("timeline", "extrude"));
    ir.design.scopes.push(scope_of(
        root.clone(),
        "timeline",
        Some(id("configuration", "base")),
        vec![body],
        EvaluationStatus::Current,
        "extrude",
    ));
    ir.design
        .configurations
        .push(configuration("base", &root, "Base"));
    (ir, root, occurrence)
}

fn current_content() -> StateContent {
    StateContent {
        base: StateBase::Current(after("extrude")),
        delta: StateDelta::default(),
    }
}

#[test]
fn an_active_stale_state_is_not_replaced_by_an_earlier_step() {
    let (_dir, path) = file(
        "stale-active.cadir.json",
        stale_active(&["f1", "f2"], &["f1"]),
    );
    let base = "test:measure:configuration#base";
    let ran = run(&[&path, "--config", "Base", "--json"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(
        ran.stderr.contains(&format!(
            "warning: measured state {base} has status stale; geometry may not reflect the selected state"
        )),
        "{}",
        ran.stderr
    );
    let report = json_at(&ran);
    assert_volume(&report, 1000.0);
    assert_state(&report, "configuration", base, SCOPE, "stale");
    refuse_stale(
        &path,
        "Base",
        &format!("the measured state {base} has status stale"),
    );
}

#[test]
fn two_earlier_steps_do_not_make_an_active_stale_state_ambiguous() {
    let (_dir, path) = file(
        "stale-active-two.cadir.json",
        stale_active(&["f1", "f1b", "f2"], &["f1", "f1b"]),
    );
    let ran = run(&[&path, "--config", "Base", "--json"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let report = json_at(&ran);
    assert_volume(&report, 1000.0);
    assert_state(
        &report,
        "configuration",
        "test:measure:configuration#base",
        SCOPE,
        "stale",
    );
}

#[test]
fn an_inactive_stale_final_state_is_not_replaced_by_an_earlier_step() {
    let (_dir, path) = file("stale-final.cadir.json", inactive_stale_final());
    let ran = run(&[&path, "--config", "ConfigB", "--json"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(ran.stderr.contains("has status stale"), "{}", ran.stderr);
    let report = json_at(&ran);
    assert_volume(&report, 3000.0);
    assert_state(&report, "configuration", WIDE, SCOPE, "stale");
    refuse_stale(
        &path,
        "ConfigB",
        &format!("the measured state {WIDE} has status stale"),
    );
}

#[test]
fn configuration_poses_move_instances_and_the_occurrence() {
    let (mut ir, root, occurrence) = placed_cube();
    let mut content = current_content();
    content
        .delta
        .poses
        .insert(occurrence_path(&occurrence), Some(translation(20.0)));
    ir.design
        .configurations
        .push(configuration("shifted", &root, "Shifted"));
    ir.design.evaluations.push(evaluation(
        "shifted",
        &root,
        Some(id("configuration", "shifted")),
        "extrude",
        Some(content),
        EvaluationStatus::Current,
    ));
    let root = root.as_str().to_owned();
    let occurrence = occurrence.as_str().to_owned();
    let (_dir, path) = file("posed.cadir.json", ir);
    let config = "test:measure:configuration#shifted";
    let instances = run(&[&path, "--config", "Shifted", "--instances", "--json"]);
    assert_eq!(instances.code, 0, "{}", instances.stderr);
    let instances = json_at(&instances);
    assert_state(&instances, "configuration", config, &root, "current");
    let body = super::only_body(&instances);
    assert_chain(body, &[&occurrence]);
    assert_centroid(body, [25.0, 5.0, 5.0]);
    let occurrence_row = run(&[
        &path,
        "--config",
        "Shifted",
        "--occurrence",
        &occurrence,
        "--json",
    ]);
    assert_eq!(occurrence_row.code, 0, "{}", occurrence_row.stderr);
    let occurrence_row = json_at(&occurrence_row);
    assert_centroid(super::only_body(&occurrence_row), [25.0, 5.0, 5.0]);
}

#[test]
fn configuration_overrides_move_and_suppress_instances() {
    let (mut ir, root, occurrence) = placed_cube();
    let content = current_content();
    let mut moved = configuration("moved", &root, "MovedCfg");
    moved.overrides.occurrences.insert(
        occurrence.clone(),
        OccurrenceOverride {
            transform: Some(translation(30.0)),
            ..OccurrenceOverride::default()
        },
    );
    let mut suppressed = configuration("suppressed", &root, "SuppressedCfg");
    suppressed.overrides.occurrences.insert(
        occurrence.clone(),
        OccurrenceOverride {
            suppressed: Some(true),
            ..OccurrenceOverride::default()
        },
    );
    ir.design.configurations.push(moved);
    ir.design.configurations.push(suppressed);
    for key in ["moved", "suppressed"] {
        ir.design.evaluations.push(evaluation(
            key,
            &root,
            Some(id("configuration", key)),
            "extrude",
            Some(content.clone()),
            EvaluationStatus::Current,
        ));
    }
    let root = root.as_str().to_owned();
    let occurrence = occurrence.as_str().to_owned();
    let (_dir, path) = file("overrides.cadir.json", ir);
    let moved_id = "test:measure:configuration#moved";
    let instances = run(&[&path, "--config", "MovedCfg", "--instances", "--json"]);
    assert_eq!(instances.code, 0, "{}", instances.stderr);
    let instances = json_at(&instances);
    assert_state(&instances, "configuration", moved_id, &root, "current");
    let body = super::only_body(&instances);
    assert_chain(body, &[&occurrence]);
    assert_centroid(body, [35.0, 5.0, 5.0]);
    let occurrence_row = run(&[
        &path,
        "--config",
        "MovedCfg",
        "--occurrence",
        &occurrence,
        "--json",
    ]);
    assert_eq!(occurrence_row.code, 0, "{}", occurrence_row.stderr);
    let occurrence_row = json_at(&occurrence_row);
    assert_centroid(super::only_body(&occurrence_row), [35.0, 5.0, 5.0]);

    let suppressed = run(&[&path, "--config", "SuppressedCfg", "--instances", "--json"]);
    assert_eq!(suppressed.code, 0, "{}", suppressed.stderr);
    let suppressed_report = json_at(&suppressed);
    assert!(
        suppressed_report["measure"]["bodies"]
            .as_array()
            .expect("bodies")
            .is_empty(),
        "{suppressed_report}"
    );
    assert_state(
        &suppressed_report,
        "configuration",
        "test:measure:configuration#suppressed",
        &root,
        "current",
    );
    let still = run(&[
        &path,
        "--config",
        "SuppressedCfg",
        "--occurrence",
        &occurrence,
        "--json",
    ]);
    assert_eq!(still.code, 0, "{}", still.stderr);
    let still = json_at(&still);
    assert_centroid(super::only_body(&still), [5.0, 5.0, 5.0]);

    let eval_moved = run(&[&path, "--evaluation", "moved", "--instances", "--json"]);
    assert_eq!(eval_moved.code, 0, "{}", eval_moved.stderr);
    let eval_moved = json_at(&eval_moved);
    assert_centroid(super::only_body(&eval_moved), [35.0, 5.0, 5.0]);

    let eval_suppressed = run(&[&path, "--evaluation", "suppressed", "--instances", "--json"]);
    assert_eq!(eval_suppressed.code, 0, "{}", eval_suppressed.stderr);
    let eval_suppressed = json_at(&eval_suppressed);
    assert!(
        eval_suppressed["measure"]["bodies"]
            .as_array()
            .expect("bodies")
            .is_empty(),
        "{eval_suppressed}"
    );
}

#[test]
fn an_evaluation_restores_occurrence_membership() {
    let mut ir = part_cube();
    shift_x(&mut ir.geometry, -5.0);
    let root = root_of(&ir);
    let part: ProductDefinitionId = id("product-definition", "block");
    let comp_a: ProductDefinitionId = id("product-definition", "comp-a");
    let comp_b: ProductDefinitionId = id("product-definition", "comp-b");
    let occ_a: OccurrenceId = id("occurrence", "comp-a");
    let occ_b: OccurrenceId = id("occurrence", "comp-b");
    let occ_p: OccurrenceId = id("occurrence", "part");
    let body = ir.geometry.bodies[0].id.clone();
    ir.model
        .product_definitions
        .push(ProductDefinition::new(comp_a.clone(), Storage::Embedded));
    let mut comp_b_def = ProductDefinition::new(comp_b.clone(), Storage::Embedded);
    comp_b_def.occurrences = vec![occ_p.clone()];
    ir.model.product_definitions.push(comp_b_def);
    own(
        &mut ir,
        &root,
        Occurrence::new(occ_a.clone(), comp_a.clone(), Some(translation(10.0))),
    );
    own(
        &mut ir,
        &root,
        Occurrence::new(occ_b.clone(), comp_b, Some(translation(100.0))),
    );
    ir.model
        .occurrences
        .push(Occurrence::new(occ_p.clone(), part, None));
    ir.design.features.push(feature("extrude"));
    ir.design.containers.push(timeline("timeline", "extrude"));
    ir.design.scopes.push(scope_of(
        root.clone(),
        "timeline",
        None,
        vec![body],
        EvaluationStatus::Current,
        "extrude",
    ));
    let mut content = full_content(ir.geometry.clone());
    content.delta.members.insert(occ_p.clone(), Some(comp_a));
    ir.design.evaluations.push(evaluation(
        "before_move",
        &root,
        None,
        "extrude",
        Some(content),
        EvaluationStatus::Current,
    ));
    let root = root.as_str().to_owned();
    let occ_a = occ_a.as_str().to_owned();
    let occ_b = occ_b.as_str().to_owned();
    let occ_p = occ_p.as_str().to_owned();
    let (_dir, path) = file("members.cadir.json", ir);
    let current = run(&[&path, "--instances", "--json"]);
    assert_eq!(current.code, 0, "{}", current.stderr);
    let current = json_at(&current);
    let current_body = super::only_body(&current);
    assert_centroid(current_body, [100.0, 5.0, 5.0]);
    assert_chain(current_body, &[&occ_b, &occ_p]);
    let before = run(&[
        &path,
        "--evaluation",
        "before_move",
        "--instances",
        "--json",
    ]);
    assert_eq!(before.code, 0, "{}", before.stderr);
    let before_report = json_at(&before);
    assert_state(
        &before_report,
        "evaluation",
        "test:measure:evaluation#before_move",
        &root,
        "current",
    );
    let before_body = super::only_body(&before_report);
    assert_centroid(before_body, [10.0, 5.0, 5.0]);
    assert_chain(before_body, &[&occ_a, &occ_p]);
}

#[test]
fn a_configuration_fallback_keeps_another_scopes_body() {
    let mut ir = part_cube();
    let block: ProductDefinitionId = id("product-definition", "block");
    let bracket: ProductDefinitionId = id("product-definition", "bracket");
    let body = ir.geometry.bodies[0].id.as_str().to_owned();
    let body_id = ir.geometry.bodies[0].id.clone();
    let mut bracket_part = ProductDefinition::new(bracket.clone(), Storage::Embedded);
    bracket_part.label = Some("Bracket".to_owned());
    ir.model.product_definitions.push(bracket_part);
    ir.design.features.push(feature("block"));
    ir.design.features.push(feature("bracket"));
    ir.design.containers.push(timeline("block", "block"));
    ir.design.containers.push(timeline("bracket", "bracket"));
    ir.design.scopes.push(scope_of(
        block.clone(),
        "block",
        Some(id("configuration", "block")),
        vec![body_id],
        EvaluationStatus::Current,
        "block",
    ));
    let mut bracket_scope = scope_of(
        bracket.clone(),
        "bracket",
        Some(id("configuration", "base")),
        Vec::new(),
        EvaluationStatus::Current,
        "bracket",
    );
    bracket_scope.current.clear();
    ir.design.scopes.push(bracket_scope);
    ir.design
        .configurations
        .push(configuration("block", &block, "Base"));
    ir.design
        .configurations
        .push(configuration("base", &bracket, "Narrow"));
    ir.design
        .configurations
        .push(configuration("wide", &bracket, "Wide"));
    ir.design.evaluations.push(evaluation(
        "wide",
        &bracket,
        Some(id("configuration", "wide")),
        "bracket",
        Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta::default(),
        }),
        EvaluationStatus::Current,
    ));
    let (_dir, path) = file("fallback-scope.cadir.json", ir);
    let ran = run(&[&path, "--config", "Wide", "--scope", "Bracket", "--json"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(!ran.stderr.contains("warning:"), "{}", ran.stderr);
    let report = json_at(&ran);
    assert_volume(&report, 1000.0);
    assert_eq!(report["measure"]["bodies"][0]["body"], body);
    assert_state(&report, "configuration", WIDE, BRACKET, "current");
}

#[test]
fn a_contentless_failed_configuration_keeps_its_status() {
    assert_contentless(EvaluationStatus::Failed, "failed");
}

#[test]
fn a_contentless_stale_configuration_keeps_its_status() {
    assert_contentless(EvaluationStatus::Stale, "stale");
}

fn assert_contentless(status: EvaluationStatus, word: &str) {
    let (_dir, path) = file("contentless.cadir.json", content_less(status));
    let ran = run(&[&path, "--config", "ConfigB", "--json"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(
        ran.stderr.contains(&format!(
            "warning: measured state {WIDE} has status {word}; geometry may not reflect the selected state"
        )),
        "{}",
        ran.stderr
    );
    let report = json_at(&ran);
    assert_volume(&report, 1000.0);
    assert_state(&report, "configuration", WIDE, SCOPE, word);
    refuse_stale(
        &path,
        "ConfigB",
        &format!("the measured state {WIDE} has status {word}"),
    );
}

#[test]
fn a_configuration_suppressing_the_tail_feature_measures_its_terminal_evaluation() {
    let mut ir = part_cube();
    let short_json = json::to_string(&ir.geometry)
        .expect("serialize short topology")
        .replace('#', "#short_");
    let mut short_geometry: Topology =
        json::from_slice(short_json.as_bytes()).expect("deserialize rekeyed topology");
    short_geometry.finalize();
    stretch_x(&mut ir.geometry, 20.0);
    let scope = root_of(&ir);
    let body = ir.geometry.bodies[0].id.clone();
    ir.design.features = vec![feature("f1"), feature("f2")];
    ir.design.containers = vec![Container::Ordered {
        id: id::<ContainerId>("container", "timeline"),
        name: None,
        kind: OrderedKind::Timeline,
        members: vec![
            Member::Feature(id("feature", "f1")),
            Member::Feature(id("feature", "f2")),
        ],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    }];
    let mut short_overrides = Overrides::default();
    short_overrides.features.insert(
        id("feature", "f2"),
        FeatureStateOverride {
            suppressed: Some(true),
            definition: None,
        },
    );
    let mut short = configuration("short", &scope, "Short");
    short.overrides = short_overrides;
    ir.design.configurations = vec![configuration("base", &scope, "Base"), short];
    ir.design.scopes = vec![scope_of(
        scope.clone(),
        "timeline",
        Some(id("configuration", "base")),
        vec![body],
        EvaluationStatus::Current,
        "f2",
    )];
    ir.design.evaluations = vec![evaluation(
        "short_after_f1",
        &scope,
        Some(id("configuration", "short")),
        "f1",
        Some(full_content(short_geometry)),
        EvaluationStatus::Current,
    )];
    let scope_str = scope.as_str().to_owned();
    let (_dir, path) = file("suppressed-tail.cadir.json", ir);
    let ran = run(&[&path, "--config", "Short", "--reject-stale", "--json"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(!ran.stderr.contains("warning:"), "{}", ran.stderr);
    let report = json_at(&ran);
    assert_volume(&report, 1000.0);
    assert_state(
        &report,
        "configuration",
        "test:measure:configuration#short",
        &scope_str,
        "current",
    );
    let faces = run(&[&path, "--config", "Short", "--faces", "--json"]);
    assert_eq!(faces.code, 0, "{}", faces.stderr);
    let faces = json_at(&faces);
    assert_eq!(
        faces["measure"]["faces"].as_array().expect("faces").len(),
        6
    );
    let edges = run(&[&path, "--config", "Short", "--edges", "--json"]);
    assert_eq!(edges.code, 0, "{}", edges.stderr);
    let edges = json_at(&edges);
    assert_eq!(
        edges["measure"]["edges"].as_array().expect("edges").len(),
        12
    );
}

#[test]
fn a_stale_current_state_warns_when_measured_as_loaded() {
    let (_current_dir, current) = file("current.cadir.json", scoped(EvaluationStatus::Current));
    let quiet = run(&[&current, "--json"]);
    assert_eq!(quiet.code, 0, "{}", quiet.stderr);
    assert!(!quiet.stderr.contains("warning:"), "{}", quiet.stderr);

    let (_stale_dir, stale) = file("stale.cadir.json", scoped(EvaluationStatus::Stale));
    let warned = run(&[&stale, "--json"]);
    assert_eq!(warned.code, 0, "{}", warned.stderr);
    assert!(
        warned.stderr.contains(&format!(
            "warning: the current state of {SCOPE} has status stale; the measured geometry may \
             not reflect the design; pass --reject-stale to refuse it"
        )),
        "{}",
        warned.stderr
    );
    assert_volume(&json_at(&warned), 1000.0);
}

#[test]
fn reject_stale_refuses_a_document_without_design_records() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    ir.set_scope(cadmpeg_core::decode::ContentScope::geometry());
    let (_dir, path) = file("geometry-only.cadir.json", ir);
    let refused = run(&[&path, "--reject-stale", "--json"]);
    assert_eq!(refused.code, 1, "{}", refused.stderr);
    let report = json_at(&refused);
    assert_eq!(report["status"], "refused", "{report}");
    assert_eq!(report["refusal"]["code"], "insufficient_depth");
    assert_eq!(
        report["refusal"]["message"],
        format!("measurement needs a design-depth decode, but {path} records geometry depth")
    );
}

#[cfg(feature = "fcstd")]
#[test]
fn an_evaluation_with_fewer_bodies_than_the_document_is_noted() {
    let path = crate::support::corpus("freecad_fcstd/fixtures/core_operations.FCStd");
    let path = path.to_str().expect("utf-8 path");
    let document = run(&[path, "--json"]);
    assert_eq!(document.code, 0, "{}", document.stderr);
    let document_bodies = json_at(&document)["measure"]["bodies"]
        .as_array()
        .expect("bodies")
        .len();

    let state = run(&[path, "--evaluation", "HoleBase.Shape.brp", "--json"]);
    assert_eq!(state.code, 0, "{}", state.stderr);
    let report = json_at(&state);
    let state_bodies = report["measure"]["bodies"]
        .as_array()
        .expect("bodies")
        .len();
    assert!(
        state_bodies < document_bodies,
        "{state_bodies} of {document_bodies}"
    );
    let id = report["measure"]["state"]["id"].as_str().expect("state id");
    assert!(
        report["measure"]["state"]["position"]
            .as_str()
            .is_some_and(|position| position.starts_with("after:")),
        "{report}"
    );
    assert!(
        state.stderr.contains(&format!(
            "note: evaluation {id} holds {state_bodies} of the {document_bodies} bodies of the \
             document; the measurement covers only that state"
        )),
        "{}",
        state.stderr
    );
}
