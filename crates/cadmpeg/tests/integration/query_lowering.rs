// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query lowering` integration tests.

use std::path::Path;
use std::process::Output;

use cadmpeg_core::serde_erase::json;
use predicates::prelude::predicate;
use serde_json::Value;
use tempfile::tempdir;

use crate::binary_support::cadmpeg;
use crate::query_support::write;

fn report(mut body: Value) -> String {
    let object = body.as_object_mut().unwrap();
    object
        .entry("ir_version")
        .or_insert_with(|| cadmpeg_core::json!(cadmpeg_ir::IR_VERSION));
    object
        .entry("command")
        .or_insert_with(|| cadmpeg_core::json!("convert"));
    object
        .entry("status")
        .or_insert_with(|| cadmpeg_core::json!("ok"));
    json::to_string(&body).unwrap()
}

fn lowering(features: &Value, boundaries: &Value) -> Value {
    cadmpeg_core::json!({
        "identity": {"kind": "native", "target": "step:ap214"},
        "lowering": {"features": features, "freeze_boundaries": boundaries}
    })
}

fn run(args: &[&str], stdin: Option<Vec<u8>>) -> Output {
    let mut command = cadmpeg();
    command.args(args);
    if let Some(stdin) = stdin {
        command.write_stdin(stdin);
    }
    command.output().unwrap()
}

fn query_file(path: &Path, json_output: bool) -> Output {
    let file = path.to_str().unwrap();
    if json_output {
        run(&["query", "lowering", file, "--json"], None)
    } else {
        run(&["query", "lowering", file], None)
    }
}

fn assert_exit_2(output: &Output, message: &str) {
    assert_eq!(
        output.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(message), "{stderr}");
}

fn envelope(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["command"], "query");
    assert_eq!(value["status"], "ok");
    assert_eq!(value["refusal"], Value::Null);
    assert_eq!(value["ir_version"], cadmpeg_ir::IR_VERSION);
    assert_eq!(value["view"], "lowering");
    assert!(value["generator"].is_string());
    value
}

#[test]
fn clean_lowering_report_prints_the_feature_table() {
    let dir = tempdir().unwrap();
    let text = report(cadmpeg_core::json!({
        "dry_run": true,
        "export": lowering(&cadmpeg_core::json!([
            {
                "source_feature": "test:design:feature#1",
                "source_name": "Sketch",
                "source_operation": {"kind": "typed", "value": "sketch"},
                "outcome": "editable",
                "target_features": ["Sketch"]
            },
            {
                "source_feature": "test:design:feature#2",
                "source_operation": {"kind": "typed", "value": "extrude"},
                "outcome": "editable",
                "target_features": ["Pad", "Pad-2"]
            },
            {
                "source_feature": "test:design:feature#3",
                "source_name": "Hole",
                "source_operation": {"kind": "native"},
                "outcome": "omitted",
                "target_features": []
            },
            {
                "source_feature": "test:design:feature#4",
                "source_name": "Stock",
                "source_operation": {"kind": "stored"},
                "outcome": "frozen",
                "target_features": ["Body"]
            }
        ]), &cadmpeg_core::json!([]))
    }));
    let path = write(dir.path(), "report.json", &text);
    let tsv = query_file(&path, false);
    assert!(
        tsv.status.success(),
        "{}",
        String::from_utf8_lossy(&tsv.stderr)
    );
    assert!(
        tsv.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&tsv.stderr)
    );
    assert_eq!(
        String::from_utf8(tsv.stdout).unwrap(),
        "\
source_feature\tsource_name\tsource_operation\toutcome\ttarget_features
test:design:feature#1\tSketch\tsketch\teditable\tSketch
test:design:feature#2\t\textrude\teditable\tPad,Pad-2
test:design:feature#3\tHole\tnative\tomitted\t
test:design:feature#4\tStock\tstored\tfrozen\tBody
"
    );

    let value = envelope(&query_file(&path, true));
    let payload = &value["payload"];
    assert_eq!(payload["command"], "convert");
    assert_eq!(payload["target"], "step:ap214");
    assert_eq!(payload["dry_run"], true);
    assert_eq!(payload["counts"]["total"], 4);
    assert_eq!(payload["counts"]["editable"], 2);
    assert_eq!(payload["counts"]["frozen"], 1);
    assert_eq!(payload["counts"]["omitted"], 1);
    assert_eq!(payload["counts"]["freeze_boundaries"], 0);
    assert_eq!(payload["freeze_boundaries"], cadmpeg_core::json!([]));
    assert_eq!(payload["features"].as_array().unwrap().len(), 4);
    assert_eq!(
        payload["features"][0]["source_feature"],
        "test:design:feature#1"
    );
    assert_eq!(payload["features"][0]["source_name"], "Sketch");
    assert_eq!(
        payload["features"][0]["source_operation"],
        cadmpeg_core::json!({"kind": "typed", "value": "sketch"})
    );
    assert_eq!(payload["features"][0]["outcome"], "editable");
    assert_eq!(
        payload["features"][0]["target_features"],
        cadmpeg_core::json!(["Sketch"])
    );
    assert!(payload["features"][1].get("source_name").is_none());
    assert_eq!(
        payload["features"][1]["source_operation"],
        cadmpeg_core::json!({"kind": "typed", "value": "extrude"})
    );
    assert_eq!(
        payload["features"][1]["target_features"],
        cadmpeg_core::json!(["Pad", "Pad-2"])
    );
    assert_eq!(
        payload["features"][2]["source_operation"],
        cadmpeg_core::json!({"kind": "native"})
    );
    assert_eq!(payload["features"][2]["outcome"], "omitted");
    assert_eq!(
        payload["features"][3]["source_operation"],
        cadmpeg_core::json!({"kind": "stored"})
    );
    assert_eq!(payload["features"][3]["outcome"], "frozen");
}

#[test]
fn freeze_boundaries_print_as_their_own_table() {
    let dir = tempdir().unwrap();
    let text = report(cadmpeg_core::json!({
        "command": "edit",
        "export": {
            "identity": {"kind": "native", "target": "step:ap242-e3"},
            "lowering": {
                "features": [
                    {
                        "source_feature": "test:design:feature#2",
                        "source_name": "Boss\t1",
                        "source_operation": {"kind": "unresolved", "value": "extrude"},
                        "outcome": "frozen",
                        "target_features": ["Cut\nA", "Keep"]
                    },
                    {
                        "source_feature": "test:design:feature#1",
                        "source_name": "Sketch",
                        "source_operation": {"kind": "typed", "value": "sketch"},
                        "outcome": "editable",
                        "target_features": ["Sketch"]
                    }
                ],
                "freeze_boundaries": [{
                    "boundary_targets": ["Cut\nA"],
                    "trigger_feature": "test:design:feature#2",
                    "frozen_features": ["test:design:feature#2"],
                    "severed_parameters": ["test:design:parameter#depth"],
                    "severed_features": ["test:design:feature#3"],
                    "live_downstream_features": ["test:design:feature#1", "test:design:feature#4"]
                }]
            }
        }
    }));
    let path = write(dir.path(), "report.json", &text);
    let tsv = query_file(&path, false);
    assert!(
        tsv.status.success(),
        "{}",
        String::from_utf8_lossy(&tsv.stderr)
    );
    assert_eq!(
        String::from_utf8(tsv.stdout).unwrap(),
        "\
source_feature\tsource_name\tsource_operation\toutcome\ttarget_features
test:design:feature#2\tBoss\\t1\textrude\tfrozen\tCut\\nA,Keep
test:design:feature#1\tSketch\tsketch\teditable\tSketch
"
    );
    assert_eq!(
        String::from_utf8(tsv.stderr).unwrap(),
        "(1 freeze boundaries; --freeze-boundaries lists them)\n"
    );
    let boundaries = run(
        &[
            "query",
            "lowering",
            path.to_str().unwrap(),
            "--freeze-boundaries",
        ],
        None,
    );
    assert!(
        boundaries.status.success(),
        "{}",
        String::from_utf8_lossy(&boundaries.stderr)
    );
    assert_eq!(
        String::from_utf8(boundaries.stdout).unwrap(),
        "\
trigger_feature\tboundary_targets\tfrozen_features\tsevered_parameters\tsevered_features\tlive_downstream_features
test:design:feature#2\tCut\\nA\ttest:design:feature#2\ttest:design:parameter#depth\ttest:design:feature#3\ttest:design:feature#1,test:design:feature#4
"
    );

    let value = envelope(&query_file(&path, true));
    let payload = &value["payload"];
    assert_eq!(payload["command"], "edit");
    assert_eq!(payload["target"], "step:ap242-e3");
    assert_eq!(payload["dry_run"], false);
    assert_eq!(payload["counts"]["total"], 2);
    assert_eq!(payload["counts"]["editable"], 1);
    assert_eq!(payload["counts"]["frozen"], 1);
    assert_eq!(payload["counts"]["omitted"], 0);
    assert_eq!(payload["counts"]["freeze_boundaries"], 1);
    assert_eq!(payload["features"][0]["source_name"], "Boss\t1");
    assert_eq!(
        payload["features"][0]["source_operation"],
        cadmpeg_core::json!({"kind": "unresolved", "value": "extrude"})
    );
    assert_eq!(
        payload["features"][0]["target_features"],
        cadmpeg_core::json!(["Cut\nA", "Keep"])
    );
    let boundary = &payload["freeze_boundaries"][0];
    assert_eq!(boundary["trigger_feature"], "test:design:feature#2");
    assert_eq!(
        boundary["boundary_targets"],
        cadmpeg_core::json!(["Cut\nA"])
    );
    assert_eq!(
        boundary["frozen_features"],
        cadmpeg_core::json!(["test:design:feature#2"])
    );
    assert_eq!(
        boundary["severed_parameters"],
        cadmpeg_core::json!(["test:design:parameter#depth"])
    );
    assert_eq!(
        boundary["severed_features"],
        cadmpeg_core::json!(["test:design:feature#3"])
    );
    assert_eq!(
        boundary["live_downstream_features"],
        cadmpeg_core::json!(["test:design:feature#1", "test:design:feature#4"])
    );
}

#[test]
fn a_writer_without_lowering_prints_the_header_and_names_the_writer() {
    let dir = tempdir().unwrap();
    let cases = [
        (
            cadmpeg_core::json!({
                "export": {"identity": {"kind": "native", "target": "step:ap214"}}
            }),
            "(target writer \"step:ap214\" reports no feature lowering)\n",
        ),
        (
            cadmpeg_core::json!({
                "export": {"identity": {"kind": "native", "target": "step:ap214"}, "lowering": null}
            }),
            "(target writer \"step:ap214\" reports no feature lowering)\n",
        ),
        (
            cadmpeg_core::json!({
                "export": {"identity": {"kind": "cadir"}}
            }),
            "(target writer \"cadir\" reports no feature lowering)\n",
        ),
        (
            cadmpeg_core::json!({"export": {}}),
            "(the writer reports no feature lowering)\n",
        ),
    ];
    for (body, message) in cases {
        let path = write(dir.path(), "report.json", &report(body));
        let output = query_file(&path, false);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "source_feature\tsource_name\tsource_operation\toutcome\ttarget_features\n"
        );
        assert_eq!(String::from_utf8_lossy(&output.stderr), message);
        let value = envelope(&query_file(&path, true));
        assert_eq!(value["payload"]["reported"], false);
    }
}

#[test]
fn a_report_without_export_exits_2() {
    let dir = tempdir().unwrap();
    let cases = [
        (
            "check.json",
            report(cadmpeg_core::json!({
                "command": "check",
                "check_report": {"entity_counts": {}, "findings": []}
            })),
            "the check report has no export section",
        ),
        (
            "null-export.json",
            report(cadmpeg_core::json!({"export": null})),
            "the convert report has no export section",
        ),
        (
            "array-export.json",
            report(cadmpeg_core::json!({"export": []})),
            "the convert report has no export section",
        ),
        (
            "model.cadir.json",
            cadmpeg_core::json!({
                "ir_version": cadmpeg_ir::IR_VERSION,
                "geometry": {"faces": [], "edges": []},
                "model": {"features": []}
            })
            .to_string(),
            "a CADIR document has no lowering report",
        ),
        (
            "model.fidelity.json",
            cadmpeg_core::json!({
                "ir_version": cadmpeg_ir::IR_VERSION,
                "ir_sha256": "abc123",
                "report": {"identity": {"kind": "unclassified", "format": "step"}}
            })
            .to_string(),
            "a decode sidecar has no lowering report",
        ),
        (
            "object.json",
            cadmpeg_core::json!({"hello": 1}).to_string(),
            "is JSON but not a recognized artifact",
        ),
    ];
    for (name, text, expected) in cases {
        let path = write(dir.path(), name, &text);
        let output = query_file(&path, false);
        assert_exit_2(&output, expected);
    }
    for text in ["[]", "true", "null"] {
        let output = run(&["query", "lowering", "-"], Some(text.as_bytes().to_vec()));
        assert_exit_2(&output, "is not a JSON object");
    }

    let path = write(dir.path(), "broken.json", "{");
    let output = query_file(&path, false);
    assert_exit_2(&output, "is not a JSON object");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("the report has no export section"),
        "{stderr}"
    );
}

#[test]
fn wrong_ir_version_keeps_the_version_error() {
    let dir = tempdir().unwrap();
    let mut command = report(cadmpeg_core::json!({
        "export": lowering(&cadmpeg_core::json!([]), &cadmpeg_core::json!([]))
    }));
    let mut value: Value = json::from_slice(command.as_bytes()).unwrap();
    value["ir_version"] = cadmpeg_core::json!("10");
    command = json::to_string(&value).unwrap();
    let path = write(dir.path(), "report.json", &command);
    let output = query_file(&path, false);
    assert_exit_2(&output, "this build reads ir_version");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("the report has no export section"),
        "{stderr}"
    );

    let cadir = write(
        dir.path(),
        "model.cadir.json",
        &cadmpeg_core::json!({
            "ir_version": "10",
            "model": {}
        })
        .to_string(),
    );
    let output = query_file(&cadir, false);
    assert_exit_2(&output, "this build reads ir_version");
}

#[test]
fn stdin_and_a_leading_bom_read_the_report() {
    let text = report(cadmpeg_core::json!({
        "dry_run": true,
        "export": lowering(&cadmpeg_core::json!([{
            "source_feature": "test:design:feature#1",
            "source_name": "Sketch",
            "source_operation": {"kind": "typed", "value": "sketch"},
            "outcome": "editable",
            "target_features": ["Sketch"]
        }]), &cadmpeg_core::json!([]))
    }));
    let expected = "\
source_feature\tsource_name\tsource_operation\toutcome\ttarget_features
test:design:feature#1\tSketch\tsketch\teditable\tSketch
";
    let stdin = run(&["query", "lowering", "-"], Some(text.clone().into_bytes()));
    assert!(
        stdin.status.success(),
        "{}",
        String::from_utf8_lossy(&stdin.stderr)
    );
    assert_eq!(String::from_utf8(stdin.stdout).unwrap(), expected);

    let mut bom = vec![0xEF, 0xBB, 0xBF];
    bom.extend(text.as_bytes());
    let dir = tempdir().unwrap();
    let path = dir.path().join("report.json");
    std::fs::write(&path, &bom).unwrap();
    let file = query_file(&path, false);
    assert!(
        file.status.success(),
        "{}",
        String::from_utf8_lossy(&file.stderr)
    );
    assert_eq!(String::from_utf8(file.stdout).unwrap(), expected);

    let bom_stdin = run(&["query", "lowering", "-", "--json"], Some(bom));
    let value = envelope(&bom_stdin);
    assert_eq!(value["payload"]["counts"]["total"], 1);
    assert_eq!(value["payload"]["counts"]["editable"], 1);
    assert_eq!(value["payload"]["dry_run"], true);
    assert_eq!(value["payload"]["target"], "step:ap214");
}

#[test]
fn empty_lowering_prints_the_header() {
    let dir = tempdir().unwrap();
    let text = report(cadmpeg_core::json!({
        "export": {"lowering": {"features": [], "freeze_boundaries": []}}
    }));
    let path = write(dir.path(), "report.json", &text);
    let tsv = query_file(&path, false);
    assert!(
        tsv.status.success(),
        "{}",
        String::from_utf8_lossy(&tsv.stderr)
    );
    assert_eq!(
        String::from_utf8(tsv.stdout).unwrap(),
        "source_feature\tsource_name\tsource_operation\toutcome\ttarget_features\n"
    );
    assert_eq!(
        String::from_utf8(tsv.stderr).unwrap(),
        "(no feature lowering rows)\n"
    );

    let json_output = query_file(&path, true);
    let value = envelope(&json_output);
    assert_eq!(value["payload"]["command"], "convert");
    assert_eq!(value["payload"]["report_status"], "ok");
    assert_eq!(value["payload"]["report_refusal"], Value::Null);
    assert_eq!(value["payload"]["reported"], true);
    assert!(value["payload"].get("target").is_none());
    assert_eq!(value["payload"]["dry_run"], false);
    assert_eq!(value["payload"]["counts"]["total"], 0);
    assert_eq!(value["payload"]["counts"]["editable"], 0);
    assert_eq!(value["payload"]["counts"]["frozen"], 0);
    assert_eq!(value["payload"]["counts"]["omitted"], 0);
    assert_eq!(value["payload"]["counts"]["freeze_boundaries"], 0);
    assert_eq!(value["payload"]["features"], cadmpeg_core::json!([]));
    assert_eq!(
        value["payload"]["freeze_boundaries"],
        cadmpeg_core::json!([])
    );
    assert_eq!(
        String::from_utf8(json_output.stderr).unwrap(),
        "(no feature lowering rows)\n"
    );
}

#[test]
fn unknown_lowering_keys_are_ignored_and_a_wrong_type_exits_2() {
    let dir = tempdir().unwrap();
    let path = write(
        dir.path(),
        "report.json",
        &report(cadmpeg_core::json!({
            "export": {
                "identity": {"kind": "native", "target": "step:ap214"},
                "lowering": {
                    "later": true,
                    "features": [{
                        "source_feature": "test:design:feature#1",
                        "source_operation": {"kind": "typed", "value": "sketch", "later": 1},
                        "outcome": "editable",
                        "target_features": ["Sketch"],
                        "later": "x"
                    }]
                }
            }
        })),
    );
    cadmpeg()
        .args(["query", "lowering", path.to_str().unwrap()])
        .assert()
        .success()
        .stdout(
            "source_feature\tsource_name\tsource_operation\toutcome\ttarget_features\n\
             test:design:feature#1\t\tsketch\teditable\tSketch\n",
        );

    let path = write(
        dir.path(),
        "report.json",
        &report(cadmpeg_core::json!({
            "export": {"identity": {"kind": "native", "target": "step:ap214"}, "lowering": {"features": "x"}}
        })),
    );
    cadmpeg()
        .args(["query", "lowering", path.to_str().unwrap()])
        .assert()
        .code(2)
        .stdout("")
        .stderr(predicate::str::contains("parsing export.lowering"));
}

#[test]
fn a_refused_report_names_the_refusal() {
    let dir = tempdir().unwrap();
    let refusal = cadmpeg_core::json!({
        "stage": "export",
        "code": "encode_failed",
        "message": "the writer stopped"
    });
    let with_export = write(
        dir.path(),
        "refused.json",
        &report(cadmpeg_core::json!({
            "status": "refused",
            "refusal": refusal,
            "export": lowering(&cadmpeg_core::json!([]), &cadmpeg_core::json!([]))
        })),
    );
    let output = query_file(&with_export, false);
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("(the convert report is refused: encode_failed: the writer stopped)"),
        "{stderr}"
    );
    let value: Value = json::from_slice(&query_file(&with_export, true).stdout).unwrap();
    assert_eq!(value["payload"]["report_status"], "refused");
    assert_eq!(value["payload"]["report_refusal"], "encode_failed");

    let without_export = write(
        dir.path(),
        "refused-early.json",
        &report(cadmpeg_core::json!({"status": "refused", "refusal": refusal})),
    );
    assert_exit_2(
        &query_file(&without_export, false),
        "the convert report is refused (encode_failed: the writer stopped) and has no export section",
    );
}

#[cfg(all(feature = "solidcraft", feature = "step"))]
mod solidcraft_export {
    use std::io::Cursor;

    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_core::json;
    use cadmpeg_core::serde_erase::json as json_value;
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
    use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken};
    use cadmpeg_ir::design::feature::{Driver, FeatureOperation};
    use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::parameter::ParameterDefinition;
    use cadmpeg_ir::document::CadIr;
    use serde_json::Value;

    use super::{envelope, run};

    use crate::query_support::write;

    fn design_options() -> DecodeOptions {
        DecodeOptions {
            demand: DecodeDepth::Design.into(),
            ..DecodeOptions::default()
        }
    }

    fn decode(source: &Value) -> CadIr {
        cadmpeg_codec_solidcraft::SolidcraftCodec
            .decode(
                &mut Cursor::new(json_value::to_vec(source).unwrap()),
                &design_options(),
            )
            .unwrap()
            .into_parts()
            .0
    }

    fn parameter_id(ir: &CadIr, name: &str) -> ParameterId {
        ir.design
            .parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .is_some_and(|found| found.as_str() == name)
            })
            .unwrap()
            .id
            .clone()
    }

    fn feature_id(ir: &CadIr, name: &str) -> FeatureId {
        ir.design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
            .id
            .clone()
    }

    fn rectangle_ir() -> CadIr {
        let mut ir = decode(&json!({
            "format":"solidcraft/87", "name":"Rectangle", "units":"mm",
            "params":[
                {"name":"w","expr":"20 mm","unit":"mm","model":false},
                {"name":"h","expr":"10 mm","unit":"mm","model":false},
                {"name":"d","expr":"2 * w + 5 mm","unit":"mm","model":false}
            ],
            "features":[
                {"id":1,"name":"Sketch","type":"sketch", "plane":{"type":"origin","name":"XY"},
                 "sketch":{"points":[{"id":"origin","pos":[0.0,0.0],"fixed":true},
                     {"id":"p1","pos":[0.0,0.0]}, {"id":"p2","pos":[20.0,0.0]},
                     {"id":"p3","pos":[20.0,10.0]}, {"id":"p4","pos":[0.0,10.0]}],
                     "curves":[{"id":"l1","type":"line","a":1,"b":2},
                         {"id":"l2","type":"line","a":2,"b":3},
                         {"id":"l3","type":"line","a":3,"b":4},
                         {"id":"l4","type":"line","a":4,"b":1}],
                     "constraints":[{"id":"k1","type":"coincident","p":0,"q":1},
                         {"id":"k2","type":"horizontal","l":0}, {"id":"k3","type":"vertical","l":1},
                         {"id":"k4","type":"horizontal","l":2}, {"id":"k5","type":"vertical","l":3},
                         {"id":"k6","type":"distance_x","p":1,"q":2,"value":20.0,"param":"w"},
                         {"id":"k7","type":"distance_y","p":2,"q":3,"value":10.0,"param":"h"}]}},
                {"id":2,"name":"Extrude1","type":"extrude","sketch":1,"profiles":{"type":"all"},
                 "extent":{"distance":"d","direction":"positive"},"operation":"new_body"}
            ]
        }));
        ir.source = None;
        let depth = parameter_id(&ir, "d");
        let FeatureOperation::Extrude(extrude) = &mut ir.design.features[1].definition.operation
        else {
            panic!("extrude");
        };
        let Some(Span::Between { end, .. }) = &mut extrude.span else {
            panic!("span");
        };
        **end = Limit::Amount(Dimension::Parameter(depth));
        ir
    }

    fn solidcraft_text(text: &str) -> Expression {
        Expression::Source {
            dialect: ExpressionDialect::Native(NonBlankString::new("solidcraft").unwrap()),
            tokens: vec![ExpressionToken::Text(text.to_owned())],
            unplaced: Vec::new(),
        }
    }

    fn dependency_cut_ir() -> CadIr {
        use cadmpeg_ir::design::evaluation::{
            Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
        };
        use cadmpeg_ir::design::options::{Boolean, BooleanOp, NativeOptions, Targets};
        use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Position};
        use cadmpeg_ir::design::selection::{
            Anchor, Members, PickTarget, Picked, Picks, Selection,
        };

        let mut source = json!({
            "format": "solidcraft/87",
            "name": "Block",
            "units": "mm",
            "params": [{"name": "w", "expr": "20 mm", "unit": "mm", "model": false}],
            "features": [{
                "id": 1,
                "name": "Box1",
                "suppressed": false,
                "type": "box",
                "corner": [0.0, 0.0, 0.0],
                "length": "w",
                "width": "10 mm",
                "height": "5 mm",
                "operation": "new_body"
            }],
            "appearances": {"bodies": {}}
        });
        source["params"] = json!([{"name":"r","expr":"2 mm","unit":"mm","model":false}]);
        source["features"] = json!([
            {"id":1,"name":"Base","type":"box","corner":[0,0,0],"length":"20 mm","width":"10 mm","height":"5 mm","operation":"new_body"},
            {"id":2,"name":"Sketch","type":"sketch","plane":{"type":"custom","plane":{"origin":[0,0,5],"x_dir":[1,0,0],"y_dir":[0,1,0]}},"sketch":{"points":[{"id":"origin","pos":[0,0],"fixed":true},{"id":"center","pos":[10,5],"fixed":true}],"curves":[{"id":"circle","type":"circle","c":1,"r":2.0}],"constraints":[{"id":"radius","type":"radius","c":0,"value":2.0,"param":"r"}]}},
            {"id":3,"name":"Extrude","type":"extrude","sketch":2,"profiles":{"type":"all"},"extent":{"distance":"5 mm","direction":"negative"},"operation":"cut"}
        ]);
        let mut ir = decode(&source);
        ir.source = None;
        let corners = [
            [0., 0., 0.],
            [20., 0., 0.],
            [20., 10., 0.],
            [0., 10., 0.],
            [0., 0., 5.],
            [20., 0., 5.],
            [20., 10., 5.],
            [0., 10., 5.],
        ];
        let faces = cadmpeg_test_support::polyhedron::box_faces([0, 1, 2, 3, 4, 5, 6, 7]);
        let refs: Vec<_> = faces.iter().map(<[usize; 4]>::as_slice).collect();
        ir.geometry = cadmpeg_test_support::polyhedron::polyhedron(&corners, &refs)
            .unwrap()
            .geometry;
        let body = ir.geometry.bodies[0].id.clone();
        ir.model.product_definitions[0].bodies = vec![body.clone()];
        ir.design.features[0].definition.operation = FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("solidcraft:unsupported"),
            marker: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        };
        let FeatureOperation::Extrude(extrude) = &mut ir.design.features[2].definition.operation
        else {
            panic!("extrude");
        };
        extrude.output.boolean = Some(Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::Selected(Selection {
                at: Anchor::Input,
                picks: Picks::Named(
                    Members::new(vec![Picked {
                        target: PickTarget::Native { within: None },
                        context: None,
                        native: None,
                        domain: None,
                        witness: None,
                        resolved: Some(vec![EntityRef::Body(body)]),
                        resolution: None,
                    }])
                    .unwrap(),
                ),
                native: None,
            })),
        });
        ir.design.evaluations = vec![Evaluation {
            id: "synthetic:test:evaluation#boundary".try_into().unwrap(),
            scope: ir.design.scopes[0].definition.clone(),
            configuration: None,
            of: Evaluated::State(Position::After(cadmpeg_ir::design::refs::Member::Feature(
                ir.design.features[0].id.clone(),
            ))),
            status: EvaluationStatus::Current,
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta {
                    records: ir.geometry.clone(),
                    ..Default::default()
                },
            }),
            native_ref: None,
        }];
        ir.design.scopes[0].current.clear();
        ir
    }

    fn freeze_ir() -> CadIr {
        let mut ir = dependency_cut_ir();
        let outside_id = FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("solidcraft", "design", "feature"),
            cadmpeg_ir::identity_key!("outside"),
        );
        let mut outside = ir.design.features[0].clone();
        outside.id = outside_id.clone();
        outside.name = Some("Outside".to_owned());
        outside.driven_by = None;
        outside.placement = None;
        outside.native_ref = None;
        outside.suppressed = None;
        outside.component = None;
        outside.unstated = None;
        if let FeatureOperation::Native {
            native_options,
            source_settings,
            ..
        } = &mut outside.definition.operation
        {
            native_options.clear();
            source_settings.clear();
        }
        ir.design.features.push(outside);

        let w_id = ParameterId::compose(
            &cadmpeg_ir::identity_namespace!("solidcraft", "design", "parameter"),
            cadmpeg_ir::identity_key!("w"),
        );
        let d_id = ParameterId::compose(
            &cadmpeg_ir::identity_namespace!("solidcraft", "design", "parameter"),
            cadmpeg_ir::identity_key!("d"),
        );
        let mut width = ir.design.parameters[0].clone();
        width.id = w_id.clone();
        width.name = NonBlankString::new("w");
        width.owner = None;
        width.definition = ParameterDefinition::Expression(solidcraft_text("20 mm"));
        let mut depth = width.clone();
        depth.id = d_id.clone();
        depth.name = NonBlankString::new("d");
        depth.definition = ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Native(NonBlankString::new("solidcraft").unwrap()),
            tokens: vec![
                ExpressionToken::Text("2 * ".to_owned()),
                ExpressionToken::Reference(ParameterRef {
                    target: RefTarget::Parameter(w_id),
                    through: None,
                }),
                ExpressionToken::Text(" + 5 mm".to_owned()),
            ],
            unplaced: Vec::new(),
        });
        ir.design.parameters.push(width);
        ir.design.parameters.push(depth);

        let FeatureOperation::Native { native_options, .. } =
            &mut ir.design.features[0].definition.operation
        else {
            panic!("base");
        };
        native_options.insert(
            cadmpeg_ir::codec_name!("solidcraft:depth"),
            NativeOption::Length(Dimension::Parameter(d_id)),
        );
        ir.design.features[0].driven_by = Some(Driver::Feature(outside_id));
        ir
    }

    fn dry_run_report(ir: &CadIr) -> Vec<u8> {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            dir.path(),
            "input.cadir.json",
            &ir.to_canonical_json().unwrap(),
        );
        let planned = dir.path().join("output.solidcraft");
        let output = run(
            &[
                "convert",
                path.to_str().unwrap(),
                "--to",
                "solidcraft",
                "-o",
                planned.to_str().unwrap(),
                "--dry-run",
                "--report",
                "-",
            ],
            None,
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    fn query_lowering(report: &[u8], json_output: bool) -> std::process::Output {
        let mut args = vec!["query", "lowering", "-"];
        if json_output {
            args.push("--json");
        }
        run(&args, Some(report.to_vec()))
    }

    #[test]
    fn convert_dry_run_reports_editable_features() {
        let ir = rectangle_ir();
        let sketch = feature_id(&ir, "Sketch");
        let extrude = feature_id(&ir, "Extrude1");
        let report = dry_run_report(&ir);
        let tsv = query_lowering(&report, false);
        assert!(
            tsv.status.success(),
            "{}",
            String::from_utf8_lossy(&tsv.stderr)
        );
        assert_eq!(
            String::from_utf8(tsv.stdout).unwrap(),
            format!(
                "\
source_feature\tsource_name\tsource_operation\toutcome\ttarget_features
{sketch}\tSketch\tsketch\teditable\tSketch
{extrude}\tExtrude1\textrude\teditable\tExtrude1
",
                sketch = sketch.as_str(),
                extrude = extrude.as_str(),
            )
        );

        let value = envelope(&query_lowering(&report, true));
        let payload = &value["payload"];
        assert_eq!(payload["command"], "convert");
        assert_eq!(payload["dry_run"], true);
        assert_eq!(payload["target"], "solidcraft:container-1-v87");
        assert_eq!(payload["counts"]["total"], 2);
        assert_eq!(payload["counts"]["editable"], 2);
        assert_eq!(payload["counts"]["frozen"], 0);
        assert_eq!(payload["counts"]["omitted"], 0);
        assert_eq!(payload["counts"]["freeze_boundaries"], 0);
        assert_eq!(payload["freeze_boundaries"], json!([]));
        assert_eq!(payload["features"][0]["source_feature"], sketch.as_str());
        assert_eq!(payload["features"][0]["outcome"], "editable");
        assert_eq!(
            payload["features"][0]["source_operation"],
            json!({"kind": "typed", "value": "sketch"})
        );
        assert_eq!(payload["features"][0]["target_features"], json!(["Sketch"]));
        assert_eq!(payload["features"][1]["source_feature"], extrude.as_str());
        assert_eq!(payload["features"][1]["outcome"], "editable");
        assert_eq!(
            payload["features"][1]["source_operation"],
            json!({"kind": "typed", "value": "extrude"})
        );
        assert_eq!(
            payload["features"][1]["target_features"],
            json!(["Extrude1"])
        );
    }

    #[test]
    fn convert_dry_run_reports_the_freeze_boundary() {
        let ir = freeze_ir();
        let base = feature_id(&ir, "Base");
        let sketch = feature_id(&ir, "Sketch");
        let extrude = feature_id(&ir, "Extrude");
        let outside = feature_id(&ir, "Outside");
        let mut severed = [parameter_id(&ir, "w"), parameter_id(&ir, "d")];
        severed.sort();
        let severed_cell = format!("{},{}", severed[0].as_str(), severed[1].as_str());
        let report = dry_run_report(&ir);
        let tsv = query_lowering(&report, false);
        assert!(
            tsv.status.success(),
            "{}",
            String::from_utf8_lossy(&tsv.stderr)
        );
        assert_eq!(
            String::from_utf8(tsv.stdout).unwrap(),
            format!(
                "\
source_feature\tsource_name\tsource_operation\toutcome\ttarget_features
{base}\tBase\tnative\tfrozen\tImport1
{sketch}\tSketch\tsketch\teditable\tSketch
{extrude}\tExtrude\textrude\teditable\tExtrude
{outside}\tOutside\tnative\tomitted\t
",
                base = base.as_str(),
                sketch = sketch.as_str(),
                extrude = extrude.as_str(),
                outside = outside.as_str(),
            )
        );
        let boundaries = run(
            &["query", "lowering", "-", "--freeze-boundaries"],
            Some(report.clone()),
        );
        assert_eq!(
            String::from_utf8(boundaries.stdout).unwrap(),
            format!(
                "\
trigger_feature\tboundary_targets\tfrozen_features\tsevered_parameters\tsevered_features\tlive_downstream_features
{base}\tImport1\t{base}\t{severed}\t{outside}\t{sketch},{extrude}
",
                base = base.as_str(),
                sketch = sketch.as_str(),
                extrude = extrude.as_str(),
                outside = outside.as_str(),
                severed = severed_cell,
            )
        );

        let value = envelope(&query_lowering(&report, true));
        let payload = &value["payload"];
        assert_eq!(payload["command"], "convert");
        assert_eq!(payload["dry_run"], true);
        assert_eq!(payload["target"], "solidcraft:container-1-v87");
        assert_eq!(payload["counts"]["total"], 4);
        assert_eq!(payload["counts"]["editable"], 2);
        assert_eq!(payload["counts"]["frozen"], 1);
        assert_eq!(payload["counts"]["omitted"], 1);
        assert_eq!(payload["counts"]["freeze_boundaries"], 1);
        assert_eq!(payload["features"][0]["outcome"], "frozen");
        assert_eq!(
            payload["features"][0]["target_features"],
            json!(["Import1"])
        );
        assert_eq!(
            payload["features"][0]["source_operation"],
            json!({"kind": "native"})
        );
        assert_eq!(payload["features"][1]["outcome"], "editable");
        assert_eq!(payload["features"][2]["outcome"], "editable");
        assert_eq!(payload["features"][3]["source_feature"], outside.as_str());
        assert_eq!(payload["features"][3]["outcome"], "omitted");
        assert_eq!(payload["features"][3]["target_features"], json!([]));
        let boundary = &payload["freeze_boundaries"][0];
        assert_eq!(boundary["trigger_feature"], base.as_str());
        assert_eq!(boundary["boundary_targets"], json!(["Import1"]));
        assert_eq!(boundary["frozen_features"], json!([base.as_str()]));
        assert_eq!(
            boundary["severed_parameters"],
            json!([severed[0].as_str(), severed[1].as_str()])
        );
        assert_eq!(boundary["severed_features"], json!([outside.as_str()]));
        assert_eq!(
            boundary["live_downstream_features"],
            json!([sketch.as_str(), extrude.as_str()])
        );
    }
}

#[cfg(all(feature = "f3d", feature = "step"))]
#[test]
fn a_step_dry_run_of_a_fusion_design_names_the_writer_without_lowering() {
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/f3d/combine_join_control.f3d");
    let convert = run(
        &[
            "convert",
            source.to_str().unwrap(),
            "--to",
            "step",
            "--dry-run",
            "--report",
            "-",
        ],
        None,
    );
    assert!(convert.status.success());
    let output = run(&["query", "lowering", "-"], Some(convert.stdout));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "source_feature\tsource_name\tsource_operation\toutcome\ttarget_features\n"
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "(target writer \"step:ap214\" reports no feature lowering)\n"
    );
}
