// SPDX-License-Identifier: Apache-2.0

use crate::validate::process::fixture::{
    assert_error, assert_no_process_finding, process_findings,
};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::process::feature::{MachiningFeature, MachiningFeatureClass};
use cadmpeg_ir::process::groups::{GroupKind, ProcessGroup, ProcessOwner};
use cadmpeg_ir::process::operation::{GeometryCombine, Tooling};
use cadmpeg_ir::process::setup::{FunctionStep, NcFunction, ProgramStep, Step};
use cadmpeg_ir::process::tool::{NcNumbers, ToolPocket};
use cadmpeg_ir::test_support::process::{document, id, native, parameter, text};

#[test]
fn tooling_and_machines_resolve() {
    let mut ir = document();
    ir.process.operations[2].tooling = Some(Tooling::Preset(id("preset", "missing")));
    assert_error(&ir, "process.operation-tooling-names-no");

    let mut ir = document();
    ir.process.presets[0].tool = Some(id("tool", "missing"));
    assert_error(&ir, "process.preset-tool-no-tool");

    let mut ir = document();
    ir.process.presets[0].tool = None;
    assert_no_process_finding(&ir);

    let mut ir = document();
    ir.process.setups[0].machine = Some(id("machine", "missing"));
    assert_error(&ir, "process.machine-no-machine");

    let mut ir = document();
    ir.process.programs[0].machine = Some(id("machine", "missing"));
    assert_error(&ir, "process.machine-no-machine");
}

#[test]
fn no_machine_has_two_pockets_holding_one_tool() {
    let mut ir = document();
    let pocket = ir.process.machines[0].pockets[0].clone();
    ir.process.machines[0].pockets.push(pocket);
    assert_error(&ir, "process.machine-two-pockets-holding");

    let mut ir = document();
    ir.process.machines[0].pockets.push(ToolPocket {
        tool: id("tool", "missing"),
        nc: NcNumbers::new(),
    });
    assert_error(&ir, "process.machine-pocket-holds-no-tool");
}

#[test]
fn machining_features_resolve_and_contain_no_cycle() {
    let mut ir = document();
    ir.process.operations[2]
        .features
        .push(id("feature", "missing"));
    assert_error(&ir, "process.operation-lists-no-machining-feature");

    let mut ir = document();
    ir.process.toolpaths[0].feature = Some(id("feature", "missing"));
    assert_error(&ir, "process.toolpath-feature-no-machining-feature");

    let mut ir = document();
    ir.process.operations[2].features.clear();
    ir.process.toolpaths[0].feature = Some(id("feature", "hole"));
    assert_error(&ir, "process.toolpath-feature-not-one-operation-lists");

    let mut ir = document();
    ir.process.features[0].class = MachiningFeatureClass::Compound {
        members: vec![id("feature", "slot")],
    };
    ir.process.features.push(MachiningFeature::new(
        id("feature", "slot"),
        MachiningFeatureClass::Replicate {
            base: id("feature", "hole"),
        },
        native("slot"),
    ));
    assert_error(
        &ir,
        "process.machining-feature-contains-itself-through-replicate",
    );
}

fn group(key: &str, kind: GroupKind) -> ProcessGroup {
    ProcessGroup::new(id("group", key), kind)
}

#[test]
fn groups_resolve_by_kind_and_nest_without_a_cycle() {
    let mut ir = document();
    ir.process.operations[2].groups.push(id("group", "missing"));
    assert_error(&ir, "process.operation-lists-no-group");

    let mut ir = document();
    ir.process.groups.push(group("other", GroupKind::Method));
    ir.process.operations[2].groups.push(id("group", "other"));
    assert_error(&ir, "process.operation-lists-second-group-one-kind");

    let mut ir = document();
    ir.process.groups[0].parent = Some(id("group", "missing"));
    assert_error(&ir, "process.group-parent-no-group");

    let mut ir = document();
    ir.process.groups.push(group(
        "part",
        GroupKind::Geometry {
            geometry: Vec::new(),
        },
    ));
    ir.process.groups[0].parent = Some(id("group", "part"));
    assert_error(&ir, "process.group-parent-another-kind");

    let mut ir = document();
    ir.process.groups[0].parent = Some(id("group", "method"));
    assert_error(&ir, "process.group-own-ancestor-through-parent");
}

#[test]
fn combine_needs_a_geometry_group() {
    let mut ir = document();
    ir.process.operations[2].geometry[0].combine = Some(GeometryCombine::Extend);
    assert_error(
        &ir,
        "process.operation-geometry-states-combine-operation-lists",
    );

    let mut ir = document();
    ir.process.operations[2].geometry[0].combine = Some(GeometryCombine::Replace);
    ir.process.groups.push(group(
        "part",
        GroupKind::Geometry {
            geometry: Vec::new(),
        },
    ));
    ir.process.operations[2].groups.push(id("group", "part"));
    crate::validate::process::fixture::assert_no_process_finding(&ir);

    let mut ir = document();
    let mut geometry = ir.process.operations[2].geometry.clone();
    geometry[0].combine = Some(GeometryCombine::Replace);
    ir.process.features[0].geometry = geometry;
    assert_error(
        &ir,
        "process.machining-feature-geometry-states-combine-only",
    );
}

#[test]
fn parameter_owners_resolve_and_names_are_unique_per_owner() {
    let mut ir = document();
    ir.process.parameters[0].owner = ProcessOwner::Tool(id("tool", "missing"));
    assert_error(&ir, "process.parameter-owner-no");

    let mut ir = document();
    let mut twin = parameter("twin", ProcessOwner::Operation(id("operation", "mill")));
    twin.name = text("depth");
    ir.process.parameters.push(twin);
    assert_error(&ir, "process.parameter-name-repeats-among-parameters");
}

#[test]
fn native_kinds_name_any_codec_and_units_match_their_quantity() {
    let mut ir = document();
    ir.process.tools[0].native_kind.codec = cadmpeg_ir::codec_id!("unknown");
    assert_no_process_finding(&ir);

    let mut ir = document();
    ir.process.tools[0].unit = Some(UnitSymbol::Deg);
    assert_error(&ir, "process.no-length-unit");

    let mut ir = document();
    ir.process.programs[0].output.unit =
        Some(cadmpeg_ir::test_support::process::constant(UnitSymbol::S));
    assert_error(&ir, "process.no-length-unit");
}

fn with_native_record(record: &str) -> cadmpeg_ir::document::CadIr {
    let mut ir = document();
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("sldprt"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("records"),
            vec![cadmpeg_ir::NativeRecord::new(
                cadmpeg_ir::ids::Identity::new(record).unwrap(),
                serde_json::Map::new(),
            )
            .unwrap()],
        );
    ir.native.finalize();
    ir
}

#[test]
fn process_native_refs_resolve() {
    let record = "sldprt:native:setup#0";
    let missing = "sldprt:native:setup#missing";
    let mut ir = with_native_record(record);
    ir.process.setups[0].native_ref = Some(cadmpeg_ir::ids::Identity::new(record).unwrap());
    ir.process.operations[0].native_ref = Some(cadmpeg_ir::ids::Identity::new(record).unwrap());
    assert_no_process_finding(&ir);

    ir.process.operations[0].native_ref = Some(cadmpeg_ir::ids::Identity::new(missing).unwrap());
    assert_error(&ir, "process.native-ref-does-not-resolve");

    let mut ir = with_native_record(record);
    ir.process.programs[0].steps.push(ProgramStep::Group {
        name: None,
        steps: vec![ProgramStep::Function(FunctionStep {
            native_ref: Some(cadmpeg_ir::ids::Identity::new(missing).unwrap()),
            ..FunctionStep::new(NcFunction::Stop)
        })],
    });
    assert_error(&ir, "process.native-ref-does-not-resolve");

    let mut ir = with_native_record(record);
    ir.process.setups[0]
        .steps
        .push(Step::Function(FunctionStep {
            native_ref: Some(cadmpeg_ir::ids::Identity::new(missing).unwrap()),
            ..FunctionStep::new(NcFunction::Stop)
        }));
    assert_error(&ir, "process.native-ref-does-not-resolve");
}

#[test]
fn toolpath_native_ref_must_resolve() {
    let record = "sldprt:native:setup#0";
    let missing = "sldprt:native:tp#missing";
    let mut ir = with_native_record(record);
    ir.process.toolpaths[0].content = cadmpeg_ir::process::toolpath::ToolpathContent::Native(
        cadmpeg_core::nonblank_literal!("sldprt:native:tp#missing"),
    );
    let findings = process_findings(&ir);
    assert!(
        findings
            .iter()
            .any(|f| f.rule.as_str() == "process.native-ref-does-not-resolve"
                && f.message.contains(missing)),
        "expected process.native-ref-does-not-resolve for {missing}, got: {findings:?}"
    );
}

#[test]
fn unresolved_function_refs_are_reported_in_step_order() {
    let function = |key: &str| FunctionStep {
        native_ref: Some(
            cadmpeg_ir::ids::Identity::new(format!("sldprt:native:setup#{key}")).unwrap(),
        ),
        ..FunctionStep::new(NcFunction::Stop)
    };
    let mut ir = with_native_record("sldprt:native:setup#0");
    ir.process.setups[0].steps.extend([
        Step::Function(function("s1")),
        Step::Folder {
            name: None,
            steps: vec![
                Step::Function(function("s2")),
                Step::Function(function("s3")),
            ],
        },
        Step::Function(function("s4")),
    ]);
    ir.process.programs[0].steps.extend([
        ProgramStep::Function(function("p1")),
        ProgramStep::Group {
            name: None,
            steps: vec![
                ProgramStep::Function(function("p2")),
                ProgramStep::Function(function("p3")),
            ],
        },
        ProgramStep::Function(function("p4")),
    ]);
    let found: Vec<(String, String)> = process_findings(&ir)
        .into_iter()
        .map(|finding| (finding.rule.as_str().to_owned(), finding.message))
        .collect();
    let expected: Vec<(String, String)> = ["s1", "s2", "s3", "s4", "p1", "p2", "p3", "p4"]
        .into_iter()
        .map(|key| {
            (
                "process.native-ref-does-not-resolve".to_owned(),
                format!("native_ref `sldprt:native:setup#{key}` does not resolve"),
            )
        })
        .collect();
    assert_eq!(found, expected);
}
