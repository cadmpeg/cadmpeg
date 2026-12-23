// SPDX-License-Identifier: Apache-2.0
//! Assembly visibility, marker omissions, and component-scoped STEP imports.

use super::*;
use crate::writer::import::test_step_exporter;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::design::container::{OrderedKind, UnorderedKind};
use cadmpeg_ir::design::ops::assembly::Place;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{
    MemberOrder, NativeOwner, OccurrencePath, SetSelection, Unordered,
};
use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::export::FeatureOperationKind;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use std::process::Command;

fn assembly_cube(nested: bool) -> (CadIr, cadmpeg_ir::ids::ProductDefinitionId) {
    let mut ir = design::cube();
    let body = ir.geometry.bodies[0].id.clone();
    let part_id: cadmpeg_ir::ids::ProductDefinitionId =
        "synthetic:test:product#part".try_into().unwrap();
    let child_id: cadmpeg_ir::ids::ProductDefinitionId =
        "synthetic:test:product#child".try_into().unwrap();
    let first_id: cadmpeg_ir::ids::OccurrenceId =
        "solidcraft:design:occurrence#1".try_into().unwrap();
    let second_id: cadmpeg_ir::ids::OccurrenceId =
        "solidcraft:design:occurrence#2".try_into().unwrap();
    let child_occurrence_id: cadmpeg_ir::ids::OccurrenceId =
        "synthetic:test:occurrence#child".try_into().unwrap();
    let translate = |x| {
        Transform::affine([
            [1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
    };
    ir.model.occurrences.extend([
        Occurrence::new(first_id.clone(), part_id.clone(), translate(10.0)),
        Occurrence::new(second_id.clone(), part_id.clone(), translate(30.0)),
    ]);
    ir.model.product_definitions[0].bodies.clear();
    ir.model.product_definitions[0]
        .occurrences
        .extend([first_id, second_id]);
    let mut part = ProductDefinition::new(part_id.clone(), Storage::Embedded);
    if nested {
        part.occurrences.push(child_occurrence_id.clone());
        let mut child = ProductDefinition::new(child_id.clone(), Storage::Embedded);
        child.bodies.push(body);
        ir.model.product_definitions.push(part);
        ir.model.product_definitions.push(child);
        ir.model.occurrences.push(Occurrence::new(
            child_occurrence_id,
            child_id.clone(),
            translate(5.0),
        ));
        (ir, child_id)
    } else {
        part.bodies.push(body);
        ir.model.product_definitions.push(part);
        (ir, part_id)
    }
}

fn ground_first(ir: &mut CadIr) {
    ir.design.scopes[0].occurrences.insert(
        ir.model.occurrences[0].id.clone(),
        cadmpeg_ir::design::scope::OccurrenceDesign {
            configuration: None,
            arrangements: Vec::new(),
            grounded: Some(true),
            flexible: None,
            parameters: BTreeMap::new(),
        },
    );
}

fn add_cube_features(
    ir: &mut CadIr,
    component: Option<cadmpeg_ir::ids::ProductDefinitionId>,
    side: f64,
) {
    design::push_sketch(
        ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [side, 0.0], [side, side], [0.0, side]]),
    );
    design::push_extrusion(ir, "Extrude", "Sketch", Boolean::NewBody, side);
    design::feature(ir, "Sketch").component = component.clone();
    design::feature(ir, "Extrude").component = component;
}

fn assembly_with_appearance() -> (CadIr, cadmpeg_ir::ids::ProductDefinitionId) {
    let (mut ir, part) = assembly_cube(false);
    let body = ir.geometry.bodies[0].id.clone();
    let appearance_id: cadmpeg_ir::ids::AppearanceId =
        "synthetic:test:appearance#red".try_into().unwrap();
    ir.model.appearances.push(Appearance {
        id: appearance_id.clone(),
        name: Some("Red".into()),
        asset_guid: None,
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: None,
        category: None,
        base_color: Some(Color::new(1.0, 0.0, 0.0, 1.0).unwrap()),
        properties: BTreeMap::new(),
        textures: Vec::new(),
    });
    ir.model.appearance_bindings.push(AppearanceBinding {
        id: "synthetic:test:appearance-binding#red".try_into().unwrap(),
        target: AppearanceTarget::Body(body).into(),
        appearance: appearance_id,
        precedence: None,
        source_entity_id: None,
        visible: None,
        channels: BTreeMap::new(),
        native_ref: None,
    });
    (ir, part)
}

fn add_native(ir: &mut CadIr, name: &str, marker: impl Into<Option<TimelineMarker>>) {
    design::push_feature(
        ir,
        name,
        FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("test:opaque"),
            marker: marker.into(),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        },
    );
}

fn add_place(ir: &mut CadIr, name: &str, constraints: Vec<cadmpeg_ir::design::ops::shared::Joint>) {
    let occurrence = ir.model.occurrences[0].id.clone();
    design::push_feature(
        ir,
        name,
        FeatureOperation::Place(Box::new(Place {
            occurrence,
            placement: None,
            scale: None,
            base: None,
            constraints,
            packaged: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        })),
    );
}

fn mark_before(ir: &mut CadIr, feature: &cadmpeg_ir::design::ids::FeatureId) {
    let root = ir.design.scopes[0].roots[0].clone();
    let container = ir
        .design
        .containers
        .iter_mut()
        .find(|container| container.id() == &root)
        .unwrap();
    let cadmpeg_ir::design::container::Container::Ordered { rollback, .. } = container else {
        panic!("timeline container")
    };
    *rollback = Some(cadmpeg_ir::design::container::Rollback::Before(
        Member::Feature(feature.clone()),
    ));
}

fn joint_from_source() -> cadmpeg_ir::design::ops::shared::Joint {
    use cadmpeg_ir::codec::DecodeOptions;
    let mut source = crate::test_support::box_document("solidcraft/87");
    source["components"] = json!([{"id": 1, "name": "Part", "parent": 0}]);
    source["occurrences"] = json!([
        {"id": 1, "component": 1, "parent": 0},
        {"id": 2, "component": 1, "parent": 0}
    ]);
    source["assembly"] = json!({"joints": [{
        "id": 10,
        "name": "Rigid",
        "kind": "rigid",
        "a": {"occurrence": 1, "snap": {"type": "frame", "origin": [0, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]}},
        "b": {"occurrence": 2, "snap": {"type": "frame", "origin": [0, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]}}
    }]});
    let decoded = crate::SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&source).unwrap()),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let ir = cadmpeg_test_support::EditableDecodeResult::from(decoded)
        .ir()
        .clone();
    ir.design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Joint(joint) => Some((**joint).clone()),
            _ => None,
        })
        .unwrap()
}

fn fallback_ir() -> (CadIr, cadmpeg_ir::design::ids::FeatureId) {
    let (mut ir, part) = assembly_with_appearance();
    add_native(&mut ir, "Unsupported", None);
    ir.design.features.last_mut().unwrap().component = Some(part);
    let trigger = ir.design.features.last().unwrap().id.clone();
    (ir, trigger)
}

fn check_live_instances(name: &str, report: &Value) {
    let bodies = report["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 2);
    assert_eq!(report["body_count"], 2);
    assert_eq!(report["total"]["volume_mm3"], 2000.0);
    let mut bounds: Vec<([f64; 3], [f64; 3])> = bodies
        .iter()
        .map(|body| {
            let min = &body["bbox"]["min"];
            let max = &body["bbox"]["max"];
            (
                [
                    min[0].as_f64().unwrap(),
                    min[1].as_f64().unwrap(),
                    min[2].as_f64().unwrap(),
                ],
                [
                    max[0].as_f64().unwrap(),
                    max[1].as_f64().unwrap(),
                    max[2].as_f64().unwrap(),
                ],
            )
        })
        .collect();
    bounds.sort_by(|left, right| left.0[0].total_cmp(&right.0[0]));
    assert_eq!(
        bounds,
        [
            ([10.0, 0.0, 0.0], [20.0, 10.0, 10.0]),
            ([30.0, 0.0, 0.0], [40.0, 10.0, 10.0])
        ],
        "{name}"
    );
    for body in bodies {
        assert_eq!(body["volume_mm3"], 1000.0, "{name}");
    }
}

fn eval_saved_json(name: &str, document: &Value) -> Option<Value> {
    let cli = solidcraft_cli_path()?;
    let pid = std::process::id();
    let source = std::env::temp_dir().join(format!("solidcraft-{name}-{pid}.json"));
    let saved = std::env::temp_dir().join(format!("solidcraft-{name}-saved-{pid}.json"));
    let report = std::env::temp_dir().join(format!("solidcraft-{name}-report-{pid}.json"));
    std::fs::write(&source, serde_json::to_vec(document).unwrap()).unwrap();
    let output = Command::new(&cli)
        .args([
            "run",
            &source.to_string_lossy(),
            "--save",
            &saved.to_string_lossy(),
            "--json-out",
            &report.to_string_lossy(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{name} save failed {}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let reopened: Value =
        cadmpeg_core::serde_erase::json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    let output = Command::new(&cli)
        .args([
            "eval",
            &saved.to_string_lossy(),
            "--json-out",
            &report.to_string_lossy(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{name} reopen failed {}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let measured: Value =
        cadmpeg_core::serde_erase::json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    for path in [source, saved, report] {
        std::fs::remove_file(path).unwrap();
    }
    for item in measured["timeline"].as_array().unwrap() {
        assert!(item["error"].is_null(), "{item}");
        assert!(item["warning"].is_null(), "{item}");
    }
    Some(json!({"saved": reopened, "measured": measured}))
}

#[test]
fn hidden_top_level_and_nested_occurrences_survive_save_and_reopen() {
    let (mut ir, _) = assembly_cube(true);
    ir.model.occurrences[0].visible = Some(false);
    ir.model.occurrences[2].visible = Some(false);
    let (output, _, _, _, _) = document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
    assert_eq!(
        output["visibility"]["hidden_occurrences"],
        json!([[1], [1, 3], [2, 3]])
    );
    if let Some(report) = eval_cli("hidden-occurrences", &output) {
        assert_eq!(report["bodies"].as_array().unwrap().len(), 2);
        assert_eq!(report["total"]["volume_mm3"], 2000.0);
        for item in report["timeline"].as_array().unwrap() {
            assert!(item["error"].is_null(), "{item}");
            assert!(item["warning"].is_null(), "{item}");
        }
    }
    if let Some(saved) = eval_saved_json("hidden-occurrences", &output) {
        assert_eq!(
            saved["saved"]["visibility"]["hidden_occurrences"],
            json!([[1], [1, 3], [2, 3]])
        );
        assert_eq!(saved["measured"]["body_count"], 2);
    }

    let mut overridden = ir;
    overridden.model.occurrences[0]
        .overrides
        .push(cadmpeg_ir::products::NestedOverride {
            path: OccurrencePath(Vec::new()),
            transform: None,
            suppressed: None,
            visible: None,
            representation: None,
        });
    assert!(matches!(
        document(&overridden, Encoding::Json, None),
        Err(CodecError::NotImplemented(reason)) if reason.contains("unsupported occurrence state")
    ));
}

#[test]
fn represented_timeline_markers_omit_with_structured_losses() {
    let (mut ir, part) = assembly_cube(false);
    add_place(&mut ir, "Place", Vec::new());
    add_native(&mut ir, "New", TimelineMarker::ComponentCreation);
    ground_first(&mut ir);
    add_native(&mut ir, "Ground", TimelineMarker::Grounding);
    add_native(&mut ir, "Position", TimelineMarker::PositionCapture);
    add_cube_features(&mut ir, Some(part), 10.0);
    let (output, _, imported, _, losses) = document(&ir, Encoding::Json, None).unwrap();
    assert!(!imported);
    assert_eq!(names_of(&output), ["Sketch", "Extrude"]);
    assert_eq!(output["occurrences"][0]["grounded"], true);
    assert_eq!(output["body_components"]["Body1"], 1);
    if let Some(report) = eval_cli("live-markers", &output) {
        check_live_instances("live-markers", &report);
    }
    assert_eq!(losses.len(), 3);
    for (name, code, severity) in [
        (
            "New",
            SolidcraftLossCode::WriterAssemblyMarkerOmitted,
            Severity::Info,
        ),
        (
            "Ground",
            SolidcraftLossCode::WriterAssemblyMarkerOmitted,
            Severity::Info,
        ),
        (
            "Position",
            SolidcraftLossCode::WriterPositionHistoryBaked,
            Severity::Warning,
        ),
    ] {
        let id = design::feature_id(name);
        assert!(
            losses.iter().any(|loss| loss.code == code.kind()
                && loss.severity == severity
                && loss.message.contains(id.as_str())),
            "{losses:?}"
        );
    }
}

#[track_caller]
fn refuses(ir: &CadIr) {
    assert!(matches!(
        document(ir, Encoding::Json, Some(test_step_exporter)),
        Err(CodecError::NotImplemented(_))
    ));
}

#[test]
fn marker_or_joint_only_assembly_imports_component_geometry() {
    for joint in [false, true] {
        let (mut ir, _) = assembly_cube(false);
        if joint {
            design::push_feature(
                &mut ir,
                "Joint",
                FeatureOperation::Joint(Box::new(joint_from_source())),
            );
        } else {
            add_place(&mut ir, "Place", Vec::new());
            add_native(&mut ir, "New", TimelineMarker::ComponentCreation);
        }
        assert!(matches!(
            document(&ir, Encoding::Json, None),
            Err(CodecError::NotImplemented(_))
        ));
        let (output, _, imported, _, losses) =
            document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
        assert!(imported);
        assert_eq!(names_of(&output), ["Import1"]);
        assert_eq!(output["body_components"]["Body1"], 1);
        assert!(!losses
            .iter()
            .any(|loss| loss.code == SolidcraftLossCode::WriterHistoryStepFallback.kind()));
        if joint {
            assert_eq!(output["assembly"]["joints"][0]["kind"], "rigid");
            if let Some(report) = eval_cli("joint-only", &output) {
                assert_eq!(report["body_count"], 2);
                assert_eq!(report["total"]["volume_mm3"], 2000.0);
            }
        } else if let Some(report) = eval_cli("marker-only", &output) {
            check_live_instances("marker-only", &report);
        }
        ir.design.scopes[0].current.clear();
        refuses(&ir);
    }
}

#[test]
fn native_root_features_cannot_drop_an_instanced_body() {
    let (mut ir, _) = assembly_cube(false);
    add_cube_features(&mut ir, None, 2.0);
    add_root_cube(&mut ir);
    refuses(&ir);
    assert!(matches!(
        document(&ir, Encoding::Json, None),
        Err(CodecError::NotImplemented(_))
    ));
}

#[test]
fn ground_requires_a_grounded_occurrence() {
    let (mut ir, _) = assembly_cube(false);
    add_native(&mut ir, "Ground", TimelineMarker::Grounding);
    refuses(&ir);
}

#[test]
fn placement_modifiers_prevent_omission() {
    use cadmpeg_ir::design::ops::assembly::PlacementBase;
    use cadmpeg_ir::design::ops::body::ScaleFactors;
    use cadmpeg_ir::scalar::NonZeroReal;

    let frame = Construction::<kinds::Frame> {
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: Some(design::frame(UnitVector3::Z_AXIS)),
        resolved_in: BTreeMap::new(),
    };
    let (mut base, _) = assembly_cube(false);
    add_place(&mut base, "Place", Vec::new());
    let check_place = |modify: &dyn Fn(&mut Place)| {
        let mut ir = base.clone();
        let FeatureOperation::Place(place) =
            &mut design::feature(&mut ir, "Place").definition.operation
        else {
            panic!("place");
        };
        modify(place);
        refuses(&ir);
    };
    check_place(&|place| place.placement = Some(frame.clone()));
    check_place(&|place| {
        place.scale = Some(ScaleFactors::Uniform(Dimension::Literal(
            NonZeroReal::new(2.0).unwrap(),
        )));
    });
    check_place(&|place| place.base = Some(PlacementBase::Parent));
    check_place(&|place| place.packaged = Some(false));
    ground_first(&mut base);
    add_native(&mut base, "New", TimelineMarker::ComponentCreation);
    add_native(&mut base, "Ground", TimelineMarker::Grounding);
    add_native(&mut base, "Position", TimelineMarker::PositionCapture);
    for name in ["Place", "New", "Ground", "Position"] {
        let mut ir = base.clone();
        design::feature(&mut ir, name).placement = Some(Box::new(frame.clone()));
        refuses(&ir);
        let mut ir = base.clone();
        design::feature(&mut ir, name).unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        refuses(&ir);
        let mut ir = base.clone();
        design::feature(&mut ir, name).definition.assembly =
            Some(cadmpeg_ir::design::ops::assembly::AssemblyContext {
                participants: BTreeMap::new(),
            });
        refuses(&ir);
    }
}

#[test]
fn inactive_or_unrepresented_markers_cannot_fall_back() {
    for kind in [
        None,
        Some(TimelineMarker::ComponentCreation),
        Some(TimelineMarker::Grounding),
        Some(TimelineMarker::PositionCapture),
    ] {
        let (mut ir, _) = fallback_ir();
        ground_first(&mut ir);
        if let Some(kind) = kind {
            add_native(&mut ir, "Marker", kind);
        } else {
            add_place(&mut ir, "Marker", Vec::new());
        }
        let mut suppressed = ir.clone();
        design::feature(&mut suppressed, "Marker").suppressed = Some(Dimension::Literal(true));
        refuses(&suppressed);
        let mut rolled = ir.clone();
        mark_before(&mut rolled, &design::feature_id("Marker"));
        refuses(&rolled);
        let options = match &mut design::feature(&mut ir, "Marker").definition.operation {
            FeatureOperation::Place(place) => &mut place.native_options,
            FeatureOperation::Native { native_options, .. } => native_options,
            _ => panic!("marker"),
        };
        options.insert(
            cadmpeg_ir::codec_name!("f3d:unread"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
        refuses(&ir);
    }
    let (mut constrained, _) = assembly_cube(false);
    add_place(&mut constrained, "Constrained", vec![joint_from_source()]);
    refuses(&constrained);
    let (mut missing, _) = assembly_cube(false);
    add_place(&mut missing, "Place", Vec::new());
    missing.model.occurrences.clear();
    missing.model.product_definitions[0].occurrences.clear();
    refuses(&missing);
    for kind in [
        TimelineMarker::ComponentCreation,
        TimelineMarker::Grounding,
        TimelineMarker::PositionCapture,
    ] {
        let mut ir = design::cube();
        add_native(&mut ir, "Marker", kind);
        refuses(&ir);
    }
}

#[test]
fn capture_position_with_a_later_joint_is_refused() {
    let (mut ir, _) = assembly_cube(false);
    add_native(&mut ir, "Position", TimelineMarker::PositionCapture);
    design::push_feature(
        &mut ir,
        "Joint",
        FeatureOperation::Joint(Box::new(joint_from_source())),
    );
    let err = document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap_err();
    assert!(err.to_string().contains("test:opaque"), "{err}");
}

#[test]
fn omitted_markers_do_not_shift_rollback() {
    let (mut ir, part) = assembly_cube(false);
    add_place(&mut ir, "Place", Vec::new());
    add_native(&mut ir, "New", TimelineMarker::ComponentCreation);
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
    );
    ground_first(&mut ir);
    add_native(&mut ir, "Ground", TimelineMarker::Grounding);
    add_native(&mut ir, "Position", TimelineMarker::PositionCapture);
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 10.0);
    design::feature(&mut ir, "Sketch").component = Some(part.clone());
    design::feature(&mut ir, "Extrude").component = Some(part);
    mark_before(&mut ir, &design::feature_id("Extrude"));
    let (output, _, _, _, _) = document(&ir, Encoding::Json, None).unwrap();
    assert_eq!(names_of(&output), ["Sketch", "Extrude"]);
    assert_eq!(output["marker"], 1);
}

#[test]
fn omitted_feature_result_is_unavailable_to_downstream_references() {
    let (mut ir, _) = assembly_cube(false);
    ground_first(&mut ir);
    add_native(&mut ir, "Ground", TimelineMarker::Grounding);
    design::push_feature(
        &mut ir,
        "Pattern",
        rectangular("Ground", Dimension::Literal(2), 20.0),
    );
    let exporters: [Option<crate::StepExporter>; 2] = [None, Some(test_step_exporter)];
    for exporter in exporters {
        let error = document(&ir, Encoding::Json, exporter).unwrap_err();
        assert!(error.to_string().contains("unavailable"), "{error}");
    }
}

#[test]
fn fallback_rejects_feature_and_driver_references_to_omitted_markers() {
    let (mut ir, _) = fallback_ir();
    add_place(&mut ir, "Place", Vec::new());
    let mut operation = translate("Place");
    let FeatureOperation::TransformBodies(transform) = &mut operation else {
        panic!("transform");
    };
    transform.bodies = design::picked(PickTarget::Feature(design::feature_id("Place")));
    design::push_feature(&mut ir, "Move", operation);
    refuses(&ir);
    design::feature(&mut ir, "Move").definition.operation = translate("Unsupported");
    design::feature(&mut ir, "Move").driven_by = Some(
        cadmpeg_ir::design::feature::Driver::Feature(design::feature_id("Place")),
    );
    refuses(&ir);
}

#[test]
fn fallback_counts_only_frozen_modeling_features() {
    let (mut ir, _) = fallback_ir();
    add_place(&mut ir, "Place", Vec::new());
    design::push_feature(
        &mut ir,
        "Joint",
        FeatureOperation::Joint(Box::new(joint_from_source())),
    );
    let body = write(
        EncodeInput::new(&ir, None),
        Encoding::Json,
        Consumption::NotConsumed,
        Some(test_step_exporter),
    )
    .unwrap();
    assert!(body
        .notes
        .iter()
        .any(|note| note == "feature outcomes: 0 live native, 1 frozen import (1 subsumed)"));
}

#[test]
fn assembly_step_fallback_reports_the_freeze_boundary() {
    let (mut ir, trigger) = fallback_ir();
    add_place(&mut ir, "Place", Vec::new());
    design::push_feature(
        &mut ir,
        "Joint",
        FeatureOperation::Joint(Box::new(joint_from_source())),
    );
    let body = write(
        EncodeInput::new(&ir, None),
        Encoding::Json,
        Consumption::NotConsumed,
        Some(test_step_exporter),
    )
    .unwrap();
    let document: Value = cadmpeg_core::serde_erase::json::from_slice(&body.bytes).unwrap();
    assert_eq!(document["features"][0]["name"], "Import1");
    assert_eq!(document["assembly"]["joints"][0]["name"], "Joint");

    let lowering = body
        .lowering
        .as_ref()
        .expect("assembly fallback reports lowering");
    let place = design::feature_id("Place");
    let joint = design::feature_id("Joint");
    let import = NonBlankString::new("Import1").unwrap();
    assert_eq!(
        lowering
            .features
            .iter()
            .map(|row| row.source_name.as_ref().map(NonBlankString::as_str))
            .collect::<Vec<_>>(),
        vec![Some("Unsupported"), Some("Place"), Some("Joint")]
    );
    let unsupported = &lowering.features[0];
    assert_eq!(unsupported.source_feature, trigger);
    assert_eq!(unsupported.source_operation, FeatureOperationKind::Native);
    assert_eq!(unsupported.outcome, LoweringOutcome::Frozen);
    assert_eq!(unsupported.target_features, vec![import.clone()]);
    assert_eq!(lowering.features[1].source_feature, place);
    assert_eq!(lowering.features[1].outcome, LoweringOutcome::Omitted);
    assert!(lowering.features[1].target_features.is_empty());
    assert_eq!(lowering.features[2].source_feature, joint);
    assert_eq!(lowering.features[2].outcome, LoweringOutcome::Editable);
    assert_eq!(
        lowering.features[2].target_features,
        vec![NonBlankString::new("Joint").unwrap()]
    );

    assert_eq!(lowering.freeze_boundaries.len(), 1);
    let boundary = &lowering.freeze_boundaries[0];
    assert_eq!(boundary.boundary_targets, vec![import]);
    assert_eq!(boundary.trigger_feature, trigger);
    assert_eq!(boundary.frozen_features, vec![trigger.clone()]);
    assert_eq!(boundary.severed_parameters, vec![]);
    assert_eq!(boundary.severed_features, vec![]);
    assert_eq!(boundary.live_downstream_features, vec![]);
    assert!(body.losses.iter().any(|loss| {
        loss.code == SolidcraftLossCode::WriterHistoryStepFallback.kind()
            && loss.message.contains(trigger.as_str())
            && loss.message.contains("has no serializer")
            && loss.message.contains("Import1 (component 1")
    }));
}

#[test]
fn assembly_input_state_read_omits_markers_and_joints_from_severed_features() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::swept::{Primitive, PrimitiveShape};
    use cadmpeg_ir::design::options::SolidOutput;
    use cadmpeg_ir::scalar::PositiveLength;

    let (mut ir, part) = assembly_with_appearance();
    add_place(&mut ir, "Place", Vec::new());
    add_native(&mut ir, "New", TimelineMarker::ComponentCreation);
    design::push_feature(
        &mut ir,
        "Joint",
        FeatureOperation::Joint(Box::new(joint_from_source())),
    );
    let side = Some(Dimension::Literal(
        PositiveLength::new(10.0).expect("length"),
    ));
    let mut native_options = NativeOptions::new();
    native_options.insert(
        cadmpeg_ir::codec_name!("solidcraft:input"),
        NativeOption::Selection(Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        }),
    );
    design::push_feature(
        &mut ir,
        "Box",
        FeatureOperation::Primitive(Box::new(Primitive {
            shape: PrimitiveShape::Box {
                size: [side.clone(), side.clone(), side],
            },
            placement: None,
            output: SolidOutput {
                body: None,
                boolean: Some(Boolean::NewBody),
            },
            native_options,
            source_settings: NativeOptions::new(),
        })),
    );
    design::feature(&mut ir, "Box").component = Some(part.clone());
    add_native(&mut ir, "Unsupported", None);
    design::feature(&mut ir, "Unsupported").component = Some(part);
    let trigger = design::feature_id("Unsupported");

    let body = write(
        EncodeInput::new(&ir, None),
        Encoding::Json,
        Consumption::NotConsumed,
        Some(test_step_exporter),
    )
    .unwrap();
    let lowering = body
        .lowering
        .as_ref()
        .expect("assembly fallback reports lowering");
    let place = design::feature_id("Place");
    let new_component = design::feature_id("New");
    let joint = design::feature_id("Joint");
    let model = design::feature_id("Box");
    let row = |id: &cadmpeg_ir::design::ids::FeatureId| {
        lowering
            .features
            .iter()
            .find(|row| &row.source_feature == id)
            .unwrap_or_else(|| panic!("row {id}"))
    };
    assert_eq!(row(&place).outcome, LoweringOutcome::Omitted);
    assert!(row(&place).target_features.is_empty());
    assert_eq!(row(&new_component).outcome, LoweringOutcome::Omitted);
    assert!(row(&new_component).target_features.is_empty());
    assert_eq!(row(&joint).outcome, LoweringOutcome::Editable);
    assert_eq!(row(&model).outcome, LoweringOutcome::Frozen);
    assert_eq!(lowering.freeze_boundaries.len(), 1);
    let boundary = &lowering.freeze_boundaries[0];
    assert_eq!(boundary.trigger_feature, trigger);
    assert_eq!(boundary.frozen_features, vec![model, trigger]);
    assert!(!boundary.severed_features.contains(&place));
    assert!(!boundary.severed_features.contains(&new_component));
    assert!(!boundary.severed_features.contains(&joint));
    assert_eq!(boundary.severed_features, Vec::new());
    assert_eq!(boundary.severed_parameters, Vec::new());
}

#[test]
fn assembly_step_fallback_imports_once_per_component_and_preserves_state() {
    let (ir, trigger) = fallback_ir();
    let (output, _, imported, _, losses) =
        document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
    assert!(imported);
    assert_eq!(output["features"].as_array().unwrap().len(), 1);
    assert_eq!(output["features"][0]["type"], "import");
    assert_eq!(output["features"][0]["component"], 1);
    assert_eq!(output["body_components"]["Body1"], 1);
    assert_eq!(output["components"].as_array().unwrap().len(), 1);
    assert_eq!(output["occurrences"].as_array().unwrap().len(), 2);
    assert_eq!(
        output["occurrences"][0]["transform"][3],
        json!([10.0, 0.0, 0.0, 1.0])
    );
    assert_eq!(
        output["occurrences"][1]["transform"][3],
        json!([30.0, 0.0, 0.0, 1.0])
    );
    assert_eq!(output["features"][0]["body_names"], json!(["Body1"]));
    assert_eq!(
        output["appearances"]["bodies"]["Body1"]["color"],
        json!([255, 0, 0])
    );
    let fallback = losses
        .iter()
        .find(|loss| loss.code == crate::loss::SolidcraftLossCode::WriterHistoryStepFallback.kind())
        .unwrap();
    assert_eq!(fallback.severity, Severity::Warning);
    assert!(
        fallback.message.contains(&trigger.to_string()),
        "{}",
        fallback.message
    );
    assert!(
        fallback.message.contains("Import1 (component 1")
            && fallback.message.contains("has no serializer"),
        "{}",
        fallback.message
    );
    if let Some(report) = eval_cli("component-step-fallback", &output) {
        check_live_instances("component-step-fallback", &report);
        for item in report["timeline"].as_array().unwrap() {
            assert!(item["error"].is_null(), "{item}");
            assert!(item["warning"].is_null(), "{item}");
        }
    }

    let mut hidden = ir.clone();
    hidden.model.occurrences[0].visible = Some(false);
    let (output, _, imported, _, _) =
        document(&hidden, Encoding::Json, Some(test_step_exporter)).unwrap();
    assert!(imported);
    assert_eq!(output["visibility"]["hidden_occurrences"], json!([[1]]));
    if let Some(saved) = eval_saved_json("component-fallback-hidden", &output) {
        check_live_instances("component-fallback-hidden", &saved["measured"]);
        assert_eq!(
            saved["saved"]["visibility"]["hidden_occurrences"],
            json!([[1]])
        );
    }
}

#[test]
fn assembly_step_fallback_requires_unambiguous_current_geometry() {
    let (ir, trigger) = fallback_ir();
    let mut rolled_back = ir.clone();
    mark_before(&mut rolled_back, &trigger);
    refuses(&rolled_back);
    let mut unowned = ir.clone();
    unowned.model.product_definitions[1].bodies.clear();
    refuses(&unowned);
    let mut shared = ir.clone();
    shared.model.product_definitions[0]
        .bodies
        .push(ir.geometry.bodies[0].id.clone());
    refuses(&shared);
    let mut missing = ir.clone();
    missing.design.scopes[0].current.clear();
    refuses(&missing);
    let mut intermediate = ir.clone();
    add_place(&mut intermediate, "Place", Vec::new());
    intermediate.design.scopes[0].current[0].at = Position::After(Member::Feature(trigger));
    refuses(&intermediate);
    let mut mismatched = ir.clone();
    mismatched.design.scopes[0].current[0].bodies[0] =
        "synthetic:test:body#other".try_into().unwrap();
    refuses(&mismatched);
    let mut inactive = ir.clone();
    inactive.model.product_definitions[1].active = Some(false);
    refuses(&inactive);
    let mut instanced = ir.clone();
    instanced.model.product_definitions[0].instance_bodies.push(
        cadmpeg_ir::products::InstanceBodies {
            occurrence: OccurrencePath(Vec::new()),
            bodies: vec![ir.geometry.bodies[0].id.clone()],
        },
    );
    refuses(&instanced);
    let mut stale = ir.clone();
    stale.design.scopes[0].current[0].status = EvaluationStatus::Stale;
    refuses(&stale);
    let mut posed = ir.clone();
    posed.design.scopes[0].current[0]
        .poses
        .insert(OccurrencePath(Vec::new()), Transform::identity());
    refuses(&posed);
    let mut wire = ir.clone();
    wire.geometry.bodies[0].kind = cadmpeg_ir::topology::BodyKind::Wire;
    refuses(&wire);
    let mut regions = ir.clone();
    regions.geometry.regions.clear();
    refuses(&regions);
    regions.geometry.regions = ir.geometry.regions.clone();
    regions
        .geometry
        .regions
        .push(ir.geometry.regions[0].clone());
    refuses(&regions);
}

#[test]
fn no_history_assembly_keeps_component_instances_and_hidden_paths() {
    let (mut ir, _) = assembly_with_appearance();
    ir.model.occurrences[0].visible = Some(false);
    let (output, _, imported, _, _) =
        document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
    assert!(imported);
    assert_eq!(output["visibility"]["hidden_occurrences"], json!([[1]]));
    assert_eq!(output["components"].as_array().unwrap().len(), 1);
    assert_eq!(output["occurrences"].as_array().unwrap().len(), 2);
    assert_eq!(output["features"][0]["component"], 1);
    assert_eq!(output["body_components"]["Body1"], 1);
    assert_eq!(
        output["appearances"]["bodies"]["Body1"]["color"],
        json!([255, 0, 0])
    );
    let body = write(
        EncodeInput::new(&ir, None),
        Encoding::Json,
        Consumption::NotConsumed,
        Some(test_step_exporter),
    )
    .unwrap();
    assert_eq!(body.notes[1..], ["feature outcome: 1 frozen import"]);
    if let Some(report) = eval_cli("no-history-assembly", &output) {
        check_live_instances("no-history-assembly", &report);
    }
}

fn add_root_cube(ir: &mut CadIr) {
    let corners = [
        [0.0, 0.0, 0.0],
        [2.0, 0.0, 0.0],
        [2.0, 2.0, 0.0],
        [0.0, 2.0, 0.0],
        [0.0, 0.0, 2.0],
        [2.0, 0.0, 2.0],
        [2.0, 2.0, 2.0],
        [0.0, 2.0, 2.0],
    ];
    let faces = cadmpeg_test_support::polyhedron::box_faces([0, 1, 2, 3, 4, 5, 6, 7]);
    let mut root = cadmpeg_test_support::polyhedron::polyhedron(
        &corners,
        &faces.each_ref().map(<[usize; 4]>::as_slice),
    )
    .unwrap()
    .geometry;
    let id = root.bodies[0].id.clone();
    ir.model.product_definitions[0].bodies.push(id.clone());
    if let Some(current) = ir.design.scopes[0].current.first_mut() {
        current.bodies.push(id);
    }
    ir.geometry.points.append(&mut root.points);
    ir.geometry.vertices.append(&mut root.vertices);
    ir.geometry.curves.append(&mut root.curves);
    ir.geometry.surfaces.append(&mut root.surfaces);
    ir.geometry.edges.append(&mut root.edges);
    ir.geometry.coedges.append(&mut root.coedges);
    ir.geometry.loops.append(&mut root.loops);
    ir.geometry.faces.append(&mut root.faces);
    ir.geometry.shells.append(&mut root.shells);
    ir.geometry.regions.append(&mut root.regions);
    ir.geometry.bodies.append(&mut root.bodies);
}

fn independent_component() -> CadIr {
    let (mut ir, trigger) = fallback_ir();
    let mut part = ir.design.scopes[0].clone();
    part.definition = ir.model.product_definitions[1].id.clone();
    let container = "synthetic:test:container#part".try_into().unwrap();
    part.roots = vec![container];
    let first = design::members(&mut ir).remove(0);
    assert_eq!(first, Member::Feature(trigger));
    ir.design.containers.push(Container::Ordered {
        id: part.roots[0].clone(),
        name: None,
        kind: OrderedKind::Timeline,
        members: vec![first],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    ir.design.features[0].component = None;
    ir.design.scopes.push(part);
    add_root_cube(&mut ir);
    add_cube_features(&mut ir, None, 2.0);
    ir.design.scopes[0].current[0].bodies = ir.model.product_definitions[0].bodies.clone();
    let depth = design::push_length(&mut ir, "Extrude", "depth", 2.0);
    let FeatureOperation::Extrude(extrude) =
        &mut design::feature(&mut ir, "Extrude").definition.operation
    else {
        panic!("extrude");
    };
    let Some(Span::Between { end, .. }) = &mut extrude.span else {
        panic!("extent");
    };
    **end = Limit::Amount(depth);
    ir
}

#[test]
fn independent_component_import_keeps_root_edits_and_body_ownership() {
    let ir = independent_component();
    let built = build_document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
    let output = &built.document;
    assert_eq!(names_of(output), ["Sketch", "Extrude", "Import1"]);
    assert_eq!(output["features"][1]["extent"]["distance"], "depth");
    assert_eq!(output["features"][2]["component"], 1);
    assert_eq!(output["body_components"], json!({"Body2": 1}));
    assert_eq!(
        output["appearances"]["bodies"]["Body2"]["color"],
        json!([255, 0, 0])
    );
    let [cut] = built.lowering.freeze_boundaries.as_slice() else {
        panic!("one component cut");
    };
    assert_eq!(cut.frozen_features, [design::feature_id("Unsupported")]);
    assert!(cut.live_downstream_features.is_empty());
    assert!(cut.severed_parameters.is_empty());
    assert_eq!(
        built.lowering.features[1].outcome,
        LoweringOutcome::Editable
    );
    assert_eq!(built.lowering.features[2].outcome, LoweringOutcome::Frozen);
    assert!(built.losses.iter().any(|loss| {
        loss.code == SolidcraftLossCode::WriterHistoryStepFallback.kind()
            && loss.message.contains(cut.trigger_feature.as_str())
    }));
    assert!(document(&ir, Encoding::Json, None).is_err());
}

/// An external document that no occurrence places has no body and no scope, so
/// it changes neither the features nor the components of the document.
#[test]
fn an_unplaced_external_document_changes_no_feature_and_no_component() {
    for base in [design::cube(), independent_component()] {
        let mut ir = base.clone();
        ir.model.product_definitions.push(ProductDefinition::new(
            "synthetic:test:product#source".try_into().unwrap(),
            Storage::External(ExternalDocument::default()),
        ));
        let expected = build_document(&base, Encoding::Json, Some(test_step_exporter)).unwrap();
        let built = build_document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
        // The product name in an imported STEP file is not compared.
        let compared = |built: &BuiltDocument| {
            let mut document = built.document.clone();
            for feature in document["features"].as_array_mut().unwrap() {
                feature.as_object_mut().unwrap().remove("step");
            }
            document
        };
        assert_eq!(compared(&built), compared(&expected));
        let omitted = |built: &BuiltDocument| {
            built
                .losses
                .iter()
                .filter(|loss| {
                    loss.code == SolidcraftLossCode::WriterExternalDocumentOmitted.kind()
                })
                .count()
        };
        assert_eq!((omitted(&expected), omitted(&built)), (0, 1));
        let products = |ir: &CadIr, built: &BuiltDocument| {
            coverage(
                ir,
                false,
                &built.sketches,
                &built.omissions,
                built.document.get("components").is_some(),
            )
            .product_definitions
        };
        assert_eq!(products(&base, &expected), ArenaDisposition::Written);
        assert_eq!(products(&ir, &built), ArenaDisposition::Reported);
    }
}

#[test]
fn independent_component_refuses_cross_scope_reads_and_ambiguous_states() {
    let ir = independent_component();
    let mut stale = ir.clone();
    stale.design.scopes[1].current[0].status = EvaluationStatus::Stale;
    refuses(&stale);
    let mut duplicate = ir.clone();
    duplicate.design.scopes[1]
        .current
        .push(ir.design.scopes[1].current[0].clone());
    refuses(&duplicate);
    let mut wrong = ir.clone();
    wrong.design.scopes[1].current[0].bodies = ir.design.scopes[0].current[0].bodies.clone();
    refuses(&wrong);
    let mut rolled = ir.clone();
    mark_before(&mut rolled, &design::feature_id("Extrude"));
    refuses(&rolled);
    let mut cross = ir.clone();
    let FeatureOperation::Native { native_options, .. } =
        &mut cross.design.features[0].definition.operation
    else {
        panic!("native");
    };
    native_options.insert(
        cadmpeg_ir::codec_name!("test:depth"),
        NativeOption::Length(Dimension::Parameter(ir.design.parameters[0].id.clone())),
    );
    refuses(&cross);
    let mut driven = ir;
    driven.design.features[0].driven_by = Some(cadmpeg_ir::design::feature::Driver::Feature(
        design::feature_id("Extrude"),
    ));
    refuses(&driven);
}

#[test]
fn unordered_imports_use_only_the_member_result_and_report_its_links() {
    let mut ir = design::cube();
    add_native(&mut ir, "First", None);
    let first = ir.design.scopes[0].current[0].clone();
    add_root_cube(&mut ir);
    add_native(&mut ir, "Second", None);
    ir.design.scopes[0].current[0].bodies = vec![ir.geometry.bodies[1].id.clone()];
    ir.design.scopes[0].current.push(first);
    let depth = design::push_length(&mut ir, "First", "depth", 10.0);
    let FeatureOperation::Native { native_options, .. } =
        &mut ir.design.features[0].definition.operation
    else {
        panic!("native");
    };
    native_options.insert(
        cadmpeg_ir::codec_name!("test:depth"),
        NativeOption::Length(depth),
    );
    ir.design.containers[0] = Container::Unordered {
        id: ir.design.scopes[0].roots[0].clone(),
        name: None,
        kind: UnorderedKind::Group,
        members: design::members(&mut ir).iter().cloned().collect(),
    };
    let built = build_document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
    assert_eq!(names_of(&built.document), ["Import1", "Import2"]);
    let [first, second] = built.lowering.freeze_boundaries.as_slice() else {
        panic!("two separate results");
    };
    assert_eq!(first.frozen_features, [design::feature_id("First")]);
    assert_eq!(
        first.severed_parameters,
        [ir.design.parameters[0].id.clone()]
    );
    assert_eq!(second.frozen_features, [design::feature_id("Second")]);
    assert!(second.severed_parameters.is_empty());
    assert_ne!(first.boundary_targets, second.boundary_targets);
    ir.design.scopes[0].current.pop();
    refuses(&ir);
}

#[test]
fn history_free_outcome_counts_component_imports() {
    let (mut ir, _) = assembly_cube(false);
    add_root_cube(&mut ir);
    let body = write(
        EncodeInput::new(&ir, None),
        Encoding::Json,
        Consumption::NotConsumed,
        Some(test_step_exporter),
    )
    .unwrap();
    assert_eq!(body.notes[1..], ["feature outcome: 2 frozen imports"]);
}

#[test]
fn root_and_instanced_component_import_only_their_own_bodies() {
    let (mut ir, _) = fallback_ir();
    add_root_cube(&mut ir);
    let (output, _, imported, _, losses) =
        document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
    assert!(imported);
    assert_eq!(names_of(&output), ["Import1", "Import2"]);
    assert_eq!(output["features"][0]["component"], 0);
    assert_eq!(output["features"][1]["component"], 1);
    assert_eq!(output["body_components"], json!({"Body1": 0, "Body2": 1}));
    assert_eq!(
        output["appearances"]["bodies"]["Body2"]["color"],
        json!([255, 0, 0])
    );
    assert!(losses
        .iter()
        .any(|loss| loss.message.contains("Import1") && loss.message.contains("Import2")));
    if let Some(report) = eval_cli("assembly-two-imports", &output) {
        assert_eq!(report["body_count"], 3);
        assert_eq!(report["total"]["volume_mm3"], 2008.0);
    }
    let body = write(
        EncodeInput::new(&ir, None),
        Encoding::Container,
        Consumption::NotConsumed,
        Some(test_step_exporter),
    )
    .unwrap();
    assert!(body
        .notes
        .iter()
        .any(|note| note == "feature outcomes: 0 live native, 2 frozen imports (1 subsumed)"));
}

#[test]
fn live_count_excludes_markers_before_a_stored_import() {
    let (mut ir, part) = assembly_cube(false);
    add_place(&mut ir, "Place", Vec::new());
    add_native(&mut ir, "New", TimelineMarker::ComponentCreation);
    ground_first(&mut ir);
    add_native(&mut ir, "Ground", TimelineMarker::Grounding);
    add_native(&mut ir, "Position", TimelineMarker::PositionCapture);
    let bodies = ir.model.product_definitions[1].bodies.clone();
    design::push_feature(
        &mut ir,
        "Base",
        FeatureOperation::Stored {
            bodies: Some(bodies),
            tessellations: Vec::new(),
            origin: cadmpeg_ir::design::feature::StoredOrigin::Base {},
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
    );
    design::feature(&mut ir, "Base").component = Some(part);
    let body = write(
        EncodeInput::new(&ir, None),
        Encoding::Json,
        Consumption::NotConsumed,
        Some(test_step_exporter),
    )
    .unwrap();
    assert!(body
        .notes
        .iter()
        .any(|note| note == "feature outcomes: 0 live native, 1 stored import"));
}

fn suppress_all(ir: &mut CadIr) {
    for occurrence in &mut ir.model.occurrences {
        occurrence.suppressed = Some(true);
    }
}

fn add_root_features(ir: &mut CadIr) {
    add_root_cube(ir);
    design::push_sketch(
        ir,
        "RootSketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]),
    );
    design::push_extrusion(ir, "RootExtrude", "RootSketch", Boolean::NewBody, 2.0);
}

fn messages(losses: &[cadmpeg_ir::report::loss::LossNote], code: SolidcraftLossCode) -> Vec<&str> {
    losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .map(|loss| loss.message.as_str())
        .collect()
}

#[track_caller]
fn holds_no_component(output: &Value) {
    for key in ["components", "occurrences", "body_components", "visibility"] {
        assert!(output.get(key).is_none(), "{key}");
    }
}

#[test]
fn a_suppressed_occurrence_leaves_the_other_placement_of_its_component() {
    let (mut ir, part) = assembly_cube(false);
    add_place(&mut ir, "Place", Vec::new());
    add_cube_features(&mut ir, Some(part), 10.0);
    ground_first(&mut ir);
    add_native(&mut ir, "Ground", TimelineMarker::Grounding);
    design::push_feature(
        &mut ir,
        "Joint",
        FeatureOperation::Joint(Box::new(joint_from_source())),
    );
    ir.model.occurrences[0].suppressed = Some(true);
    ir.model.occurrences[0].visible = Some(false);
    let built = build_document(&ir, Encoding::Json, None).unwrap();
    let output = &built.document;
    assert_eq!(names_of(output), ["Sketch", "Extrude"]);
    assert_eq!(output["components"].as_array().unwrap().len(), 1);
    let [occurrence] = output["occurrences"].as_array().unwrap().as_slice() else {
        panic!("one occurrence");
    };
    assert_eq!(occurrence["component"], output["components"][0]["id"]);
    assert_eq!(occurrence["transform"][3], json!([30.0, 0.0, 0.0, 1.0]));
    assert!(output.get("visibility").is_none());
    assert!(output.get("assembly").is_none());

    let id = ir.model.occurrences[0].id.as_str();
    let omitted = messages(
        &built.losses,
        SolidcraftLossCode::WriterSuppressedOccurrenceOmitted,
    );
    assert_eq!(omitted.len(), 1);
    assert!(omitted[0].contains(id) && omitted[0].contains("It is suppressed"));
    assert!(messages(
        &built.losses,
        SolidcraftLossCode::WriterSuppressedComponentOmitted
    )
    .is_empty());
    let features = messages(
        &built.losses,
        SolidcraftLossCode::WriterSuppressedOccurrenceFeatureOmitted,
    );
    assert_eq!(features.len(), 2);
    for (message, name) in features.iter().zip(["Place", "Joint"]) {
        assert!(message.contains(design::feature_id(name).as_str()));
        assert!(message.contains(id));
    }
    let markers = messages(
        &built.losses,
        SolidcraftLossCode::WriterAssemblyMarkerOmitted,
    );
    assert_eq!(markers.len(), 1);
    assert!(markers[0].contains("Every grounded occurrence is left out"));
    for row in &built.lowering.features {
        let kept = matches!(
            row.source_name.as_ref().map(NonBlankString::as_str),
            Some("Sketch" | "Extrude")
        );
        assert_eq!(row.outcome == LoweringOutcome::Editable, kept, "{row:?}");
    }
    let arenas = coverage(&ir, true, &built.sketches, &built.omissions, true);
    assert_eq!(arenas.occurrences, ArenaDisposition::Reported);
    assert_eq!(arenas.product_definitions, ArenaDisposition::Written);
    assert_eq!(arenas.bodies, ArenaDisposition::Written);
    if let Some(report) = eval_cli("suppressed-occurrence", output) {
        assert_eq!(report["body_count"], 1);
        assert_eq!(report["total"]["volume_mm3"], 1000.0);
    }
}

#[test]
fn a_component_that_only_suppressed_occurrences_reach_is_left_out() {
    for nested in [false, true] {
        let (mut ir, owner) = assembly_cube(nested);
        add_cube_features(&mut ir, Some(owner.clone()), 10.0);
        add_root_features(&mut ir);
        ir.model.occurrences[0].suppressed = Some(true);
        ir.model.occurrences[1].suppressed = Some(true);
        if nested {
            ir.model.occurrences[2].visible = Some(false);
        }
        let built = build_document(&ir, Encoding::Json, None).unwrap();
        let output = &built.document;
        assert_eq!(names_of(output), ["RootSketch", "RootExtrude"]);
        holds_no_component(output);
        assert_eq!(
            messages(
                &built.losses,
                SolidcraftLossCode::WriterSuppressedOccurrenceOmitted
            )
            .len(),
            ir.model.occurrences.len()
        );
        let components = messages(
            &built.losses,
            SolidcraftLossCode::WriterSuppressedComponentOmitted,
        );
        assert_eq!(components.len(), ir.model.product_definitions.len() - 1);
        let message = components
            .iter()
            .find(|message| message.contains(owner.as_str()))
            .unwrap();
        assert!(message.contains(ir.geometry.bodies[0].id.as_str()));
        for name in ["Sketch", "Extrude"] {
            assert!(message.contains(design::feature_id(name).as_str()));
        }
        let arenas = coverage(&ir, true, &built.sketches, &built.omissions, false);
        assert_eq!(arenas.product_definitions, ArenaDisposition::Reported);
        assert_eq!(arenas.bodies, ArenaDisposition::Reported);
        assert_eq!(arenas.design.sketches, ArenaDisposition::Reported);
        assert_eq!(arenas.design.sketch_entities, ArenaDisposition::Reported);
        if let Some(report) = eval_cli("suppressed-component", output) {
            assert_eq!(report["body_count"], 1);
            assert_eq!(report["total"]["volume_mm3"], 8.0);
        }
    }
}

#[test]
fn a_nested_component_stays_where_another_placement_reaches_it() {
    let (mut ir, child) = assembly_cube(true);
    add_cube_features(&mut ir, Some(child.clone()), 10.0);
    let direct: cadmpeg_ir::ids::OccurrenceId =
        "synthetic:test:occurrence#direct".try_into().unwrap();
    ir.model.product_definitions[0]
        .occurrences
        .push(direct.clone());
    ir.model
        .occurrences
        .push(Occurrence::new(direct, child, Some(Transform::default())));
    ir.model.occurrences[0].suppressed = Some(true);
    ir.model.occurrences[1].suppressed = Some(true);
    let (output, _, _, _, losses) = document(&ir, Encoding::Json, None).unwrap();
    assert_eq!(names_of(&output), ["Sketch", "Extrude"]);
    let [component] = output["components"].as_array().unwrap().as_slice() else {
        panic!("one component");
    };
    let [occurrence] = output["occurrences"].as_array().unwrap().as_slice() else {
        panic!("one occurrence");
    };
    assert_eq!(occurrence["component"], component["id"]);
    assert_eq!(component["parent"], 0);
    let omitted = messages(
        &losses,
        SolidcraftLossCode::WriterSuppressedOccurrenceOmitted,
    );
    assert_eq!(omitted.len(), 3);
    assert!(omitted[2].contains("inside a component"));
}

#[test]
fn a_kept_feature_that_uses_an_omitted_feature_freezes() {
    let (mut ir, part) = assembly_cube(false);
    add_cube_features(&mut ir, Some(part), 10.0);
    add_root_features(&mut ir);
    design::push_feature(&mut ir, "Move", translate("Extrude"));
    suppress_all(&mut ir);
    assert!(document(&ir, Encoding::Json, None).is_err());
    let built = build_document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
    assert_eq!(names_of(&built.document), ["Import1"]);
    assert_eq!(built.document["features"][0]["component"], 0);
    let [cut] = built.lowering.freeze_boundaries.as_slice() else {
        panic!("one freeze");
    };
    assert_eq!(cut.trigger_feature, design::feature_id("Move"));
    assert_eq!(
        cut.frozen_features,
        ["RootSketch", "RootExtrude", "Move"].map(design::feature_id)
    );
    assert!(cut
        .severed_features
        .contains(&design::feature_id("Extrude")));
}

fn body_pick(name: &str) -> PickTarget {
    PickTarget::FeatureResult(design::feature_id(name))
}

fn end_face(name: &str) -> PickTarget {
    PickTarget::Entity(TopoName::Generated {
        kind: NameKind::Face,
        feature: design::feature_id(name),
        role: Some(GenerationRole::End),
        generator: None,
        index: None,
    })
}

fn unresolved_pick() -> PickTarget {
    PickTarget::Native {
        within: Some(NativeOwner::Feature(design::feature_id("Extrude"))),
    }
}

fn unread<O: MemberOrder>() -> Selection<O> {
    Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    }
}

fn unread_after_omitted() -> SetSelection {
    Selection {
        at: Anchor::Pinned(Position::After(Member::Feature(design::feature_id(
            "Extrude",
        )))),
        ..unread()
    }
}

fn two_picks(first: PickTarget, second: PickTarget) -> SetSelection {
    let mut picks = Vec::new();
    for target in [first, second] {
        let Picks::Named(members) = design::picked::<Unordered>(target).picks else {
            panic!("named pick");
        };
        picks.extend(members.into_vec());
    }
    Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(picks).unwrap()),
        native: None,
    }
}

fn hole(start: Option<SetSelection>, targets: Option<Targets>) -> FeatureOperation {
    use cadmpeg_ir::design::ops::dressup::{Bore, Hole, HolePositions, HoleShape};
    let position = Construction::<kinds::Point> {
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: Some(point3(5.0, 5.0, 0.0)),
        resolved_in: BTreeMap::new(),
    };
    let direction = Construction::<kinds::Direction> {
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: Some(UnitVector3::Z_AXIS),
        resolved_in: BTreeMap::new(),
    };
    FeatureOperation::Hole(Box::new(Hole {
        positions: HolePositions::Placed(vec![position]),
        start,
        direction: Some(direction),
        shape: HoleShape::Bore(Bore {
            diameter: Some(Dimension::Literal(
                cadmpeg_ir::scalar::PositiveLength::new(1.0).unwrap(),
            )),
            head: None,
            taper: None,
            bottom: None,
            near_chamfer: None,
            neck_chamfer: None,
            far_chamfer: None,
        }),
        extent: Some(Limit::ThroughAll),
        standard: None,
        thread: None,
        targets,
        series: Vec::new(),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn combine(target: Option<SetSelection>, tools_after: ToolDisposition) -> FeatureOperation {
    FeatureOperation::Combine(Box::new(Combine {
        target,
        tools: design::picked(body_pick("Extrude")),
        op: Some(BooleanOp::Cut),
        tools_after: Some(tools_after),
        new_component: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn cut(targets: Option<Targets>) -> FeatureOperation {
    FeatureOperation::Extrude(Box::new(design::extrusion(
        design::sketch_id("Sketch"),
        Boolean::Apply {
            op: BooleanOp::Cut,
            targets,
        },
        1.0,
    )))
}

fn thicken(targets: Option<Targets>) -> FeatureOperation {
    FeatureOperation::Thicken(Box::new(cadmpeg_ir::design::ops::dressup::Thicken {
        faces: design::picked(end_face("Extrude")),
        thickness: None,
        boolean: Some(Boolean::Apply {
            op: BooleanOp::Cut,
            targets,
        }),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

#[test]
fn an_omitted_feature_that_can_change_a_kept_body_freezes() {
    let selected = |name| Some(Targets::Selected(design::picked(body_pick(name))));
    let kept = ToolDisposition::Kept;
    for (case, operation, native) in [
        ("cut omitted", cut(selected("Extrude")), true),
        ("cut kept", cut(selected("RootExtrude")), false),
        ("cut all", cut(Some(Targets::All)), false),
        ("cut unstated", cut(None), false),
        (
            "cut unread",
            cut(Some(Targets::Selected(unread_after_omitted()))),
            false,
        ),
        (
            "cut one unresolved",
            cut(Some(Targets::Selected(two_picks(
                body_pick("Extrude"),
                unresolved_pick(),
            )))),
            false,
        ),
        (
            "combine omitted",
            combine(Some(design::picked(body_pick("Extrude"))), kept),
            true,
        ),
        ("combine unstated", combine(None, kept), false),
        ("combine unread", combine(Some(unread()), kept), false),
        (
            "combine unresolved",
            combine(Some(design::picked(unresolved_pick())), kept),
            false,
        ),
        ("hole omitted", hole(None, selected("Extrude")), true),
        (
            "hole unread",
            hole(
                Some(design::picked(end_face("Extrude"))),
                Some(Targets::unread(Anchor::Input)),
            ),
            false,
        ),
        ("thicken omitted", thicken(selected("Extrude")), true),
        ("thicken all", thicken(Some(Targets::All)), false),
    ] {
        let (mut ir, part) = assembly_cube(false);
        add_cube_features(&mut ir, Some(part.clone()), 10.0);
        add_root_features(&mut ir);
        design::push_feature(&mut ir, "Change", operation);
        design::feature(&mut ir, "Change").component = Some(part);
        suppress_all(&mut ir);
        let built = build_document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
        holds_component_free(&built.document);
        if native {
            assert_eq!(
                names_of(&built.document),
                ["RootSketch", "RootExtrude"],
                "{case}"
            );
            assert!(built.lowering.freeze_boundaries.is_empty(), "{case}");
        } else {
            assert_eq!(names_of(&built.document), ["Import1"], "{case}");
            let [boundary] = built.lowering.freeze_boundaries.as_slice() else {
                panic!("{case}: one freeze");
            };
            assert_eq!(
                boundary.trigger_feature,
                design::feature_id("Change"),
                "{case}"
            );
        }
    }
}

#[test]
fn a_kept_feature_with_an_unread_target_after_an_omitted_body_freezes() {
    let unread_hole = || hole(None, Some(Targets::unread(Anchor::Input)));
    let mut unread_move = translate("Extrude");
    let FeatureOperation::TransformBodies(transform) = &mut unread_move else {
        panic!("transform");
    };
    transform.bodies = design::picked(PickTarget::Native { within: None });
    for (operation, part_first, native) in [
        (unread_hole(), true, false),
        (unread_hole(), false, true),
        (unread_move.clone(), true, false),
        (unread_move, false, true),
    ] {
        let (mut ir, part) = assembly_cube(false);
        if part_first {
            add_cube_features(&mut ir, Some(part.clone()), 10.0);
        }
        add_root_features(&mut ir);
        design::push_feature(&mut ir, "Change", operation);
        if !part_first {
            add_cube_features(&mut ir, Some(part), 10.0);
        }
        suppress_all(&mut ir);
        let built = build_document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
        let fallback = messages(&built.losses, SolidcraftLossCode::WriterHistoryStepFallback);
        if native {
            assert_eq!(
                names_of(&built.document),
                ["RootSketch", "RootExtrude", "Change"]
            );
            assert!(fallback.is_empty());
        } else {
            assert_eq!(names_of(&built.document), ["Import1"]);
            assert_eq!(fallback.len(), 1);
            assert!(fallback[0].contains(design::feature_id("Change").as_str()));
            assert!(fallback[0].contains("an omitted component has a body that it can be"));
        }
    }
}

#[test]
fn a_kept_component_that_makes_an_omitted_body_is_refused() {
    let (mut ir, _) = assembly_cube(false);
    add_cube_features(&mut ir, None, 10.0);
    add_root_features(&mut ir);
    suppress_all(&mut ir);
    let error = document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("makes a body that it does not own"),
        "{error}"
    );
}

#[test]
fn a_position_capture_of_omitted_occurrences_is_left_out() {
    let (mut ir, part) = assembly_cube(false);
    add_cube_features(&mut ir, Some(part), 10.0);
    add_native(&mut ir, "Position", TimelineMarker::PositionCapture);
    add_root_features(&mut ir);
    suppress_all(&mut ir);
    let (output, _, _, _, losses) = document(&ir, Encoding::Json, None).unwrap();
    assert_eq!(names_of(&output), ["RootSketch", "RootExtrude"]);
    let captures = messages(&losses, SolidcraftLossCode::WriterPositionHistoryBaked);
    assert_eq!(captures.len(), 1);
    assert!(captures[0].contains("Every occurrence is left out"));
}

#[test]
fn an_active_configuration_that_changes_a_suppression_is_refused() {
    use cadmpeg_ir::design::configuration::{DesignConfiguration, OccurrenceOverride, Overrides};
    for (base, configured, accepted) in [
        (true, false, false),
        (false, true, false),
        (true, true, true),
        (false, false, true),
    ] {
        let (mut ir, part) = assembly_cube(false);
        add_cube_features(&mut ir, Some(part), 10.0);
        ir.model.occurrences[0].suppressed = Some(base);
        let id: cadmpeg_ir::design::ids::ConfigurationId =
            "synthetic:test:configuration#active".try_into().unwrap();
        let mut overrides = Overrides::default();
        overrides.occurrences.insert(
            ir.model.occurrences[0].id.clone(),
            OccurrenceOverride {
                suppressed: Some(configured),
                ..OccurrenceOverride::default()
            },
        );
        ir.design.configurations.push(DesignConfiguration {
            id: id.clone(),
            scope: ir.design.scopes[0].definition.clone(),
            name: None,
            position: None,
            parent: None,
            comment: None,
            overrides,
            active_arrangements: std::collections::BTreeSet::new(),
            materials: Vec::new(),
            unstated: None,
            native_ref: None,
        });
        ir.design.scopes[0].active_configuration = Some(id);
        let result = document(&ir, Encoding::Json, None);
        if accepted {
            let (output, _, _, _, _) = result.unwrap();
            assert_eq!(
                output["occurrences"].as_array().unwrap().len(),
                if base { 1 } else { 2 }
            );
        } else {
            let error = result.unwrap_err().to_string();
            assert!(error.contains("changes the suppression"), "{error}");
        }
    }
}

fn drop_geometry(ir: &mut CadIr) {
    ir.geometry = CadIr::empty().geometry;
    for product in &mut ir.model.product_definitions {
        product.bodies.clear();
    }
    ir.design.scopes[0].current.clear();
}

fn fillet(pick: PickTarget) -> FeatureOperation {
    use cadmpeg_ir::design::ops::dressup::{BlendControls, Fillet, FilletSection, FilletSize};
    let Picks::Named(picks) = design::picked::<Ordered>(pick).picks else {
        panic!("named pick");
    };
    let mut picks = picks.into_vec();
    picks[0].witness = Some(witness_at([10.0, 10.0, 5.0]));
    FeatureOperation::Fillet(Box::new(Fillet {
        sets: vec![FilletSet::Edges {
            edges: Selection {
                at: Anchor::Input,
                picks: Picks::Named(Members::new(picks).unwrap()),
                native: None,
            },
            section: FilletSection {
                size: Some(FilletSize::Radius(Dimension::Literal(
                    cadmpeg_ir::scalar::PositiveLength::new(1.0).unwrap(),
                ))),
                profile: None,
                weight: None,
            },
            spine: None,
            hold: [None, None],
        }],
        controls: BlendControls {
            corner_style: None,
            corners: Vec::new(),
            limits: Vec::new(),
            keep: None,
            transitions: Vec::new(),
            overflow: None,
            keep_features: None,
            round_corners: None,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

#[test]
fn a_cut_with_an_unread_target_after_an_omitted_body_is_refused_beside_two_kept_bodies() {
    let unread = || Some(Targets::unread(Anchor::Input));
    let named = || Some(Targets::Selected(design::picked(body_pick("RootExtrude"))));
    for (targets, part_first, native) in [
        (None, true, false),
        (unread(), true, false),
        (named(), true, true),
        (unread(), false, true),
    ] {
        let (mut ir, part) = assembly_cube(false);
        if part_first {
            add_cube_features(&mut ir, Some(part.clone()), 10.0);
        }
        add_root_features(&mut ir);
        for (key, boolean) in [
            ("SecondExtrude", Boolean::NewBody),
            (
                "Change",
                Boolean::Apply {
                    op: BooleanOp::Cut,
                    targets,
                },
            ),
        ] {
            design::push_extrusion(&mut ir, key, "RootSketch", boolean, 1.0);
        }
        if !part_first {
            add_cube_features(&mut ir, Some(part), 10.0);
        }
        suppress_all(&mut ir);
        drop_geometry(&mut ir);
        let result = document(&ir, Encoding::Json, None);
        if native {
            assert_eq!(
                names_of(&result.unwrap().0),
                ["RootSketch", "RootExtrude", "SecondExtrude", "Change"]
            );
        } else {
            let error = result.unwrap_err().to_string();
            assert!(
                error.contains("an omitted component has a body that it can be"),
                "{error}"
            );
        }
    }
}

#[test]
fn a_blend_without_a_body_after_an_omitted_body_is_refused_beside_two_kept_bodies() {
    for part_first in [true, false] {
        let (mut ir, part) = assembly_cube(false);
        if part_first {
            add_cube_features(&mut ir, Some(part.clone()), 10.0);
        }
        add_root_features(&mut ir);
        design::push_extrusion(
            &mut ir,
            "SecondExtrude",
            "RootSketch",
            Boolean::NewBody,
            3.0,
        );
        design::push_feature(
            &mut ir,
            "Blend",
            fillet(PickTarget::Native { within: None }),
        );
        if !part_first {
            add_cube_features(&mut ir, Some(part), 10.0);
        }
        suppress_all(&mut ir);
        drop_geometry(&mut ir);
        let result = document(&ir, Encoding::Json, None);
        if part_first {
            let error = result.unwrap_err().to_string();
            assert!(
                error.contains("an omitted component has a body that it can be"),
                "{error}"
            );
        } else {
            let (output, _, _, _, _) = result.unwrap();
            assert_eq!(
                names_of(&output),
                ["RootSketch", "RootExtrude", "SecondExtrude", "Blend"]
            );
        }
    }
}

#[test]
fn an_omitted_cut_is_judged_without_decoded_geometry() {
    for (targets, accepted) in [
        (Some(Targets::All), false),
        (
            Some(Targets::Selected(design::picked(body_pick("Extrude")))),
            true,
        ),
    ] {
        let (mut ir, part) = assembly_cube(false);
        add_cube_features(&mut ir, Some(part.clone()), 10.0);
        add_root_features(&mut ir);
        design::push_feature(&mut ir, "Change", cut(targets));
        design::feature(&mut ir, "Change").component = Some(part);
        suppress_all(&mut ir);
        drop_geometry(&mut ir);
        let result = document(&ir, Encoding::Json, None);
        if accepted {
            let (output, _, _, _, _) = result.unwrap();
            assert_eq!(names_of(&output), ["RootSketch", "RootExtrude"]);
        } else {
            let error = result.unwrap_err().to_string();
            assert!(
                error.contains("can change a body of another component"),
                "{error}"
            );
        }
    }
}

#[test]
fn an_omitted_cut_changes_nothing_when_no_kept_component_has_a_body() {
    let (mut ir, part) = assembly_cube(false);
    add_cube_features(&mut ir, Some(part.clone()), 10.0);
    design::push_sketch(
        &mut ir,
        "RootSketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]),
    );
    design::push_feature(&mut ir, "Change", cut(Some(Targets::All)));
    design::feature(&mut ir, "Change").component = Some(part);
    suppress_all(&mut ir);
    let (output, _, _, _, _) = document(&ir, Encoding::Json, None).unwrap();
    assert_eq!(names_of(&output), ["RootSketch"]);
}

fn holds_component_free(output: &Value) {
    assert!(output.get("components").is_none());
    assert!(output.get("occurrences").is_none());
}

#[test]
fn an_omitted_component_without_kept_history_imports_only_the_kept_bodies() {
    let (mut ir, _) = assembly_with_appearance();
    suppress_all(&mut ir);
    let mut empty = ir.clone();
    let (output, blobs, imported, _, _) = document(&empty, Encoding::Json, None).unwrap();
    assert!(names_of(&output).is_empty());
    assert!(blobs.is_empty() && !imported);
    holds_no_component(&output);
    add_native(&mut empty, "New", TimelineMarker::ComponentCreation);
    let (_, _, _, _, losses) = document(&empty, Encoding::Json, None).unwrap();
    assert!(
        messages(&losses, SolidcraftLossCode::WriterAssemblyMarkerOmitted)[0]
            .contains("Every component is left out")
    );

    add_root_cube(&mut ir);
    let (output, _, imported, _, _) =
        document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
    assert!(imported);
    assert_eq!(names_of(&output), ["Import1"]);
    assert_eq!(output["features"][0]["component"], 0);
    assert_eq!(output["body_components"], json!({"Body1": 0}));
    holds_component_free(&output);
}

#[test]
fn an_omitted_independent_component_leaves_the_root_history() {
    let mut ir = independent_component();
    suppress_all(&mut ir);
    let built = build_document(&ir, Encoding::Json, None).unwrap();
    assert_eq!(names_of(&built.document), ["Sketch", "Extrude"]);
    holds_no_component(&built.document);
    assert!(built.lowering.freeze_boundaries.is_empty());
    assert!(messages(
        &built.losses,
        SolidcraftLossCode::WriterSuppressedComponentOmitted
    )[0]
    .contains(design::feature_id("Unsupported").as_str()));
}
