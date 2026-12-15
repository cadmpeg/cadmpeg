// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::evaluation::CurrentState;
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken};
use cadmpeg_ir::design::feature::{Driver, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterOwner};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::export::{FeatureOperationKind, LoweringOutcome, WritePath};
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

fn solidcraft_text(text: &str) -> Expression {
    Expression::Source {
        dialect: ExpressionDialect::Native(NonBlankString::new("solidcraft").unwrap()),
        tokens: vec![ExpressionToken::Text(text.to_owned())],
        unplaced: Vec::new(),
    }
}

fn rectangle_ir() -> CadIr {
    let source = json!({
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
    });
    let decoded = EditableDecodeResult::from(
        crate::SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(&source).unwrap()),
                &design_options(),
            )
            .unwrap(),
    );
    let mut ir = decoded.ir().clone();
    ir.source = None;
    let depth = parameter(&ir, "d");
    let FeatureOperation::Extrude(extrude) = &mut ir.design.features[1].definition.operation else {
        panic!("extrude");
    };
    let Some(Span::Between { end, .. }) = &mut extrude.span else {
        panic!("span");
    };
    **end = Limit::Amount(Dimension::Parameter(depth));
    ir
}

fn freeze_ir() -> CadIr {
    let mut ir = crate::integration_tests::sketch_writer::dependency_cut_ir();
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
