// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::configuration::{Arrangement, Overrides, ParameterOverride};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::CurrentState;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{ArrangementId, FeatureId, ParameterId};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterOwner};
use cadmpeg_ir::design::spreadsheet::{CellAddress, Spreadsheet, SpreadsheetCell};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::export::{FeatureOperationKind, LoweringOutcome, WritePath};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_test_support::solidcraft::{solidcraft_text, with_outside_driver};
use cadmpeg_test_support::EditableDecodeResult;

use super::*;

fn design_options() -> DecodeOptions {
    DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    }
}

fn synthesize(ir: &CadIr) -> (cadmpeg_ir::report::export::ExportReport, serde_json::Value) {
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let report = plan.report().clone();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let document = cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    (report, document)
}

fn named<'a>(ir: &'a CadIr, name: &str) -> &'a cadmpeg_ir::design::feature::Feature {
    ir.design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("feature {name}"))
}

fn parameter(ir: &CadIr, name: &str) -> ParameterId {
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|found| found.as_str() == name)
        })
        .unwrap_or_else(|| panic!("parameter {name}"))
        .id
        .clone()
}

fn rectangle_ir() -> CadIr {
    cadmpeg_test_support::solidcraft::rectangle_ir(|source| {
        crate::SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(source).unwrap()),
                &design_options(),
            )
            .unwrap()
            .into_parts()
            .0
    })
}

#[test]
fn box_dimensions_do_not_reuse_the_base_cache_under_an_arrangement() {
    let mut ir = design::cube_with_extrusion();
    let Dimension::Parameter(id) = design::push_length::<Length>(&mut ir, "Boss", "box_side", 10.0)
    else {
        panic!("box parameter")
    };
    let arrangement: ArrangementId = "test:design:arrangement#one".try_into().unwrap();
    let mut overrides = Overrides::default();
    overrides.parameters.insert(
        id.clone(),
        ParameterOverride {
            expression: Some(solidcraft_text("15 mm")),
            value: Some(ParameterValue::Number(FiniteReal::new(15.0).unwrap())),
        },
    );
    ir.design.arrangements.push(Arrangement {
        id: arrangement.clone(),
        scope: ir.design.scopes[0].definition.clone(),
        name: None,
        kind: None,
        configuration: None,
        overrides,
        appearances: Vec::new(),
        moves: Vec::new(),
        nested: Vec::new(),
        unstated: None,
        native_ref: None,
    });
    ir.design.scopes[0].active_arrangements.insert(arrangement);
    assert_eq!(effective_numbers(&ir).unwrap()[&id], 15.0);
    ir.design.arrangements[0]
        .overrides
        .parameters
        .get_mut(&id)
        .unwrap()
        .value = None;
    assert!(!effective_numbers(&ir).unwrap().contains_key(&id));
}

#[test]
fn spreadsheet_layout_loss_preserves_the_live_depth_cell() {
    let mut ir = rectangle_ir();
    let depth = parameter(&ir, "d");
    let mut feature = ir.design.features[0].clone();
    feature.id = "test:design:feature#sheet".try_into().unwrap();
    feature.native_ref = None;
    feature.name = Some("Dimensions".into());
    let sheet = Spreadsheet::new(
        "test:design:spreadsheet#sheet".try_into().unwrap(),
        vec![SpreadsheetCell {
            address: CellAddress::new(1, 1).unwrap(),
            parameter: depth.clone(),
        }],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        None,
    )
    .unwrap();
    feature.definition.operation = FeatureOperation::Spreadsheet(sheet.id.clone());
    let owner = feature.id.clone();
    ir.design.spreadsheets.push(sheet);
    ir.design.features.push(feature);
    let Container::Ordered { members, .. } = &mut ir.design.containers[0] else {
        panic!("timeline");
    };
    members.insert(0, Member::Feature(owner.clone()));
    let cell = ir
        .design
        .parameters
        .iter_mut()
        .find(|p| p.id == depth)
        .unwrap();
    cell.owner = Some(ParameterOwner::Feature(owner.clone()));
    cell.position = None;
    let (report, output) = synthesize(&ir);
    assert_eq!(names_of(&output), ["Sketch", "Extrude1"]);
    assert_eq!(output["features"][1]["extent"]["distance"], "d");
    assert!(output["params"]
        .as_array()
        .unwrap()
        .iter()
        .any(|param| { param["name"] == "d" && param["expr"] == "2 * w + 5 mm" }));
    assert!(report.losses.iter().any(|loss| {
        loss.code == SolidcraftLossCode::WriterSpreadsheetLayoutOmitted.kind()
            && loss.message.contains(owner.as_str())
    }));
    assert!(report.lowering().unwrap().freeze_boundaries.is_empty());

    ir.design.parameters.retain(|p| p.id != depth);
    assert!(document(
        &ir,
        Encoding::Json,
        Some(crate::writer::import::test_step_exporter)
    )
    .is_err());
}

fn freeze_ir() -> CadIr {
    with_outside_driver(crate::integration_tests::sketch_writer::dependency_cut_ir())
}

#[test]
fn replay_and_patch_report_every_feature_editable() {
    let json =
        serde_json::to_vec_pretty(&crate::test_support::box_document("solidcraft/57")).unwrap();
    let decoded = EditableDecodeResult::from(
        crate::SolidcraftCodec
            .decode(&mut Cursor::new(&json), &design_options())
            .unwrap(),
    );
    let replay = crate::test_support::encoder()
        .plan(
            EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity()))
                .with_target(TargetRequest::Inherit),
        )
        .unwrap();
    assert!(matches!(
        replay.report().write_path(),
        WritePath::VerbatimReplay { .. }
    ));
    assert_every_feature_editable(decoded.ir(), replay.report().lowering());

    let mut patched = decoded;
    for parameter in &mut patched.ir_mut().design.parameters {
        if parameter
            .name
            .as_ref()
            .is_some_and(|name| name.as_str() == "w")
        {
            parameter.definition = ParameterDefinition::Expression(solidcraft_text("35 mm"));
        }
    }
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(patched.ir(), Some(patched.source_fidelity()))
                .with_target(TargetRequest::Inherit),
        )
        .unwrap();
    assert!(matches!(
        plan.report().write_path(),
        WritePath::Patched { .. }
    ));
    assert_every_feature_editable(patched.ir(), plan.report().lowering());
}

fn assert_every_feature_editable(
    ir: &CadIr,
    lowering: Option<&cadmpeg_ir::report::export::LoweringReport>,
) {
    let lowering = lowering.expect("a retained write reports lowering");
    assert!(lowering.freeze_boundaries.is_empty());
    let sources: Vec<&FeatureId> = lowering
        .features
        .iter()
        .map(|row| &row.source_feature)
        .collect();
    let features: Vec<&FeatureId> = ir
        .design
        .features
        .iter()
        .map(|feature| &feature.id)
        .collect();
    assert_eq!(sources, features);
    for (row, feature) in lowering.features.iter().zip(&ir.design.features) {
        assert_eq!(row.outcome, LoweringOutcome::Editable);
        assert_eq!(
            row.target_features
                .iter()
                .map(NonBlankString::as_str)
                .collect::<Vec<_>>(),
            feature.name.as_deref().into_iter().collect::<Vec<_>>()
        );
    }
}

#[test]
fn clean_parametric_lowering_reports_editable_features() {
    let ir = rectangle_ir();
    let (report, document) = synthesize(&ir);
    assert!(matches!(report.write_path(), WritePath::Synthesized { .. }));
    let lowering = report
        .lowering()
        .expect("synthesized write reports lowering");
    assert!(lowering.freeze_boundaries.is_empty());

    let sketch = named(&ir, "Sketch");
    let extrude = named(&ir, "Extrude1");
    assert_eq!(lowering.features.len(), 2);
    let sketch_row = &lowering.features[0];
    let extrude_row = &lowering.features[1];
    assert_eq!(sketch_row.source_feature, sketch.id);
    assert_eq!(
        sketch_row.source_name.as_ref().map(NonBlankString::as_str),
        Some("Sketch")
    );
    assert_eq!(
        sketch_row.source_operation,
        FeatureOperationKind::Typed(OperationFamily::Sketch)
    );
    assert_eq!(sketch_row.outcome, LoweringOutcome::Editable);
    assert_eq!(extrude_row.source_feature, extrude.id);
    assert_eq!(
        extrude_row.source_name.as_ref().map(NonBlankString::as_str),
        Some("Extrude1")
    );
    assert_eq!(
        extrude_row.source_operation,
        FeatureOperationKind::Typed(OperationFamily::Extrude)
    );
    assert_eq!(extrude_row.outcome, LoweringOutcome::Editable);

    let written = document["features"].as_array().unwrap();
    assert_eq!(written[0]["name"], "Sketch");
    assert_eq!(written[1]["name"], "Extrude1");
    assert_eq!(written[1]["extent"]["distance"], "d");
    assert_eq!(
        sketch_row.target_features,
        vec![NonBlankString::new("Sketch").unwrap()]
    );
    assert_eq!(
        extrude_row.target_features,
        vec![NonBlankString::new("Extrude1").unwrap()]
    );
    let depth = document["params"]
        .as_array()
        .unwrap()
        .iter()
        .find(|parameter| parameter["name"] == "d")
        .unwrap();
    assert_eq!(depth["expr"], "2 * w + 5 mm");
}

#[test]
fn a_feature_with_unread_operands_is_not_written_live() {
    let mut ir = freeze_ir();
    let id = named(&ir, "Extrude").id.clone();
    let extrude = ir.design.features.iter_mut().find(|held| held.id == id);
    extrude.unwrap().unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    let (report, document) = synthesize(&ir);
    let rows = &report.lowering().unwrap().features;
    let row = rows.iter().find(|row| row.source_feature == id).unwrap();
    assert_ne!(row.outcome, LoweringOutcome::Editable);
    let mut written = document["features"].as_array().unwrap().iter();
    assert!(written.all(|record| record["name"] != "Extrude"));
}

#[test]
fn the_cleanup_of_a_result_that_the_target_does_not_hold_is_named() {
    let mut ir = rectangle_ir();
    let id = named(&ir, "Extrude1").id.clone();
    let named_in = |ir: &CadIr| {
        let (report, document) = synthesize(ir);
        assert_eq!(document["features"][1]["name"], "Extrude1");
        report.losses.iter().any(|loss| {
            loss.code.to_string() == "export/value.unwritable"
                && loss.message.contains("splitter boundaries")
                && loss.message.contains(id.as_str())
        })
    };
    assert!(!named_in(&ir));
    let features = &mut ir.design.features;
    let extrude = features.iter_mut().find(|held| held.id == id).unwrap();
    extrude.definition.refine = Some(true);
    assert!(named_in(&ir));
}

#[test]
fn history_step_fallback_reports_the_freeze_boundary() {
    let ir = freeze_ir();
    let (report, document) = synthesize(&ir);
    assert!(matches!(report.write_path(), WritePath::Synthesized { .. }));
    let base = named(&ir, "Base");
    let sketch = named(&ir, "Sketch");
    let extrude = named(&ir, "Extrude");
    let outside = named(&ir, "Outside");
    let width = parameter(&ir, "w");
    let depth = parameter(&ir, "d");
    let lowering = report
        .lowering()
        .expect("synthesized write reports lowering");
    assert_eq!(lowering.features.len(), 4);

    let row = |name: &str| {
        lowering
            .features
            .iter()
            .find(|row| {
                row.source_name
                    .as_ref()
                    .is_some_and(|found| found.as_str() == name)
            })
            .unwrap_or_else(|| panic!("row {name}"))
    };
    let base_row = row("Base");
    let sketch_row = row("Sketch");
    let extrude_row = row("Extrude");
    let outside_row = row("Outside");
    let import = NonBlankString::new("Import1").unwrap();
    assert_eq!(base_row.source_feature, base.id);
    assert_eq!(base_row.outcome, LoweringOutcome::Frozen);
    assert_eq!(base_row.target_features, vec![import.clone()]);
    assert_eq!(sketch_row.source_feature, sketch.id);
    assert_eq!(sketch_row.outcome, LoweringOutcome::Editable);
    assert_eq!(
        sketch_row.target_features,
        vec![NonBlankString::new("Sketch").unwrap()]
    );
    assert_eq!(extrude_row.source_feature, extrude.id);
    assert_eq!(extrude_row.outcome, LoweringOutcome::Editable);
    assert_eq!(
        extrude_row.target_features,
        vec![NonBlankString::new("Extrude").unwrap()]
    );
    assert_eq!(outside_row.source_feature, outside.id);
    assert_eq!(outside_row.outcome, LoweringOutcome::Omitted);
    assert!(outside_row.target_features.is_empty());

    let written = document["features"].as_array().unwrap();
    assert_eq!(written[0]["name"], "Import1");
    assert_eq!(written[0]["type"], "import");
    assert_eq!(written[1]["name"], "Sketch");
    assert_eq!(written[2]["name"], "Extrude");

    assert_eq!(lowering.freeze_boundaries.len(), 1);
    let boundary = &lowering.freeze_boundaries[0];
    assert_eq!(boundary.boundary_targets, vec![import]);
    assert_eq!(boundary.trigger_feature, base.id);
    assert_eq!(boundary.frozen_features, vec![base.id.clone()]);
    assert_eq!(
        boundary.live_downstream_features,
        vec![sketch.id.clone(), extrude.id.clone()]
    );
    let mut severed_parameters = vec![width, depth];
    severed_parameters.sort();
    assert_eq!(boundary.severed_parameters, severed_parameters);
    assert_eq!(boundary.severed_features, vec![outside.id.clone()]);

    assert!(report.losses.iter().any(|loss| {
        loss.code == crate::loss::SolidcraftLossCode::WriterHistoryStepFallback.kind()
            && loss.message.contains(base.id.as_str())
            && loss.message.contains("Import1")
            && loss.message.contains("cut boundary 1")
            && loss.message.contains("subsumed into Import1")
    }));
}

fn current_anchor_ir() -> CadIr {
    let mut ir = freeze_ir();
    let extrude_id = named(&ir, "Extrude").id.clone();
    let Container::Ordered { members, .. } = &ir.design.containers[0] else {
        panic!("timeline");
    };
    let Member::Feature(last) = members.last().cloned().expect("timeline feature") else {
        panic!("timeline feature");
    };
    assert_eq!(last, extrude_id);

    let FeatureOperation::Native { native_options, .. } =
        &mut ir.design.features[0].definition.operation
    else {
        panic!("base");
    };
    native_options.insert(
        cadmpeg_ir::codec_name!("solidcraft:current"),
        NativeOption::Selection(Selection {
            at: Anchor::Current,
            picks: Picks::Unread,
            native: None,
        }),
    );

    let live_id = ParameterId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "design", "parameter"),
        cadmpeg_ir::identity_key!("live"),
    );
    let mut live = ir.design.parameters[0].clone();
    live.id = live_id.clone();
    live.name = NonBlankString::new("live");
    live.owner = Some(ParameterOwner::Feature(extrude_id.clone()));
    live.definition = ParameterDefinition::Expression(solidcraft_text("8 mm"));
    ir.design.parameters.push(live);

    let extrude_at = ir
        .design
        .features
        .iter()
        .position(|feature| feature.name.as_deref() == Some("Extrude"))
        .expect("extrude");
    let FeatureOperation::Extrude(extrude) =
        &mut ir.design.features[extrude_at].definition.operation
    else {
        panic!("extrude");
    };
    let Some(Span::Between { end, .. }) = &mut extrude.span else {
        panic!("span");
    };
    **end = Limit::Amount(Dimension::Parameter(live_id));

    ir.design.scopes[0].current = vec![CurrentState {
        at: Position::After(Member::Feature(extrude_id)),
        bodies: ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect(),
        poses: BTreeMap::default(),
        status: EvaluationStatus::Current,
        native_ref: None,
    }];
    ir
}

fn canvas_prefix_ir() -> CadIr {
    let mut ir = freeze_ir();
    let mut canvas = ir.design.features[0].clone();
    canvas.id = "synthetic:test:feature#canvas".try_into().unwrap();
    canvas.name = Some("Canvas".to_owned());
    canvas.driven_by = None;
    canvas.placement = None;
    canvas.component = None;
    canvas.unstated = None;
    canvas.suppressed = None;
    canvas.native_ref = None;
    canvas.definition.assembly = None;
    canvas.definition.operation = FeatureOperation::Native {
        kind: cadmpeg_ir::codec_name!("f3d:Canvas"),
        marker: Some(TimelineMarker::ReferenceImage),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    };
    let id = canvas.id.clone();
    ir.design.features.insert(0, canvas);
    let Container::Ordered { members, .. } = &mut ir.design.containers[0] else {
        panic!("timeline");
    };
    members.insert(0, Member::Feature(id));
    ir
}

#[test]
fn current_state_read_keeps_live_features_out_of_the_freeze_boundary() {
    let ir = current_anchor_ir();
    let (report, _) = synthesize(&ir);
    let sketch = named(&ir, "Sketch");
    let extrude = named(&ir, "Extrude");
    let outside = named(&ir, "Outside");
    let lowering = report
        .lowering()
        .expect("synthesized write reports lowering");
    assert_eq!(lowering.freeze_boundaries.len(), 1);
    let boundary = &lowering.freeze_boundaries[0];
    assert_eq!(
        boundary.live_downstream_features,
        vec![sketch.id.clone(), extrude.id.clone()]
    );
    assert!(!boundary.severed_features.contains(&sketch.id));
    assert!(!boundary.severed_features.contains(&extrude.id));
    assert_eq!(boundary.severed_features, vec![outside.id.clone()]);
    let mut severed_parameters = vec![parameter(&ir, "w"), parameter(&ir, "d")];
    severed_parameters.sort();
    assert_eq!(boundary.severed_parameters, severed_parameters);
    assert!(!boundary
        .severed_parameters
        .contains(&parameter(&ir, "live")));
}

#[test]
fn native_kind_alone_never_authorizes_marker_omission() {
    for kind in [
        cadmpeg_ir::codec_name!("f3d:Canvas"),
        cadmpeg_ir::codec_name!("f3d:Ground"),
        cadmpeg_ir::codec_name!("f3d:Position"),
        cadmpeg_ir::codec_name!("f3d:NewComponent"),
    ] {
        let mut ir = rectangle_ir();
        ir.design.features[0].definition.operation = FeatureOperation::Native {
            kind,
            marker: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        };
        let error = document(&ir, Encoding::Json, None).unwrap_err();
        assert!(error.to_string().contains("has no serializer"), "{error}");
    }
}

#[test]
fn canvas_before_the_cut_stays_omitted_from_the_freeze_boundary() {
    let ir = canvas_prefix_ir();
    let (report, _) = synthesize(&ir);
    let canvas = named(&ir, "Canvas");
    let base = named(&ir, "Base");
    let lowering = report
        .lowering()
        .expect("synthesized write reports lowering");
    let canvas_row = lowering
        .features
        .iter()
        .find(|row| row.source_feature == canvas.id)
        .expect("canvas row");
    assert_eq!(canvas_row.outcome, LoweringOutcome::Omitted);
    assert!(canvas_row.target_features.is_empty());
    assert_eq!(lowering.freeze_boundaries.len(), 1);
    let boundary = &lowering.freeze_boundaries[0];
    assert_eq!(boundary.frozen_features, vec![base.id.clone()]);
    assert!(!boundary.frozen_features.contains(&canvas.id));
    assert!(!boundary.severed_features.contains(&canvas.id));
    assert!(report.losses.iter().any(|loss| {
        loss.code == crate::loss::SolidcraftLossCode::WriterPresentationFeatureOmitted.kind()
            && loss.message.contains(canvas.id.as_str())
            && loss.message.contains("f3d:Canvas")
    }));
}
