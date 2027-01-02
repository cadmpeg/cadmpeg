// SPDX-License-Identifier: Apache-2.0
//! What the writer states of the bodies, patterns, joints, and looks that a
//! `SolidCraft` document stated.

use super::*;
use crate::test_support::design_ir;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceLimits};
use cadmpeg_ir::codec::write::{ArenaCoverage, ArenaDisposition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Color;
use cadmpeg_test_support::solidcraft::rectangle;

fn plate() -> Vec<Value> {
    vec![
        rectangle(
            1,
            "Sketch",
            &json!({"type": "origin", "name": "XY"}),
            [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]],
        ),
        json!({"id": 2, "name": "Plate", "type": "extrude", "sketch": 1,
            "profiles": {"type": "all"}, "operation": "new_body",
            "extent": {"distance": "10 mm", "direction": "positive"}}),
    ]
}

fn block(id: u64, operation: &str) -> Value {
    json!({"id": id, "name": format!("Block{id}"), "type": "box", "corner": [100.0, 0.0, 0.0],
        "length": "5 mm", "width": "5 mm", "height": "5 mm", "operation": operation})
}

fn split_top(plane: u64) -> [Value; 2] {
    [
        json!({"id": plane, "name": "Plane", "type": "construction_plane",
            "plane": {"type": "offset", "base": {"type": "origin", "name": "XZ"}, "distance": "10 mm"}}),
        json!({"id": plane + 1, "name": "Split", "type": "split_face", "body": "Body1",
            "faces": [[20.0, 15.0, 10.0]], "face_names": ["F2:top"],
            "plane": {"type": "construction", "feature": plane}}),
    ]
}

fn read(features: Vec<Value>) -> CadIr {
    design_ir(
        &json!({"format": "solidcraft/87", "name": "Design", "units": "mm", "params": [],
        "features": Value::Array(features)}),
    )
}

fn write(ir: &CadIr) -> Result<super::super::GeneratedDocument, CodecError> {
    document(
        ir,
        Encoding::Json,
        Some(super::super::super::import::test_step_exporter),
    )
}

fn records(features: Vec<Value>) -> Value {
    write(&read(features)).unwrap().0["features"].take()
}

fn codes(losses: &[LossNote], code: SolidcraftLossCode) -> usize {
    losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .count()
}

#[test]
fn a_scaled_or_deleted_body_gives_no_face_to_a_later_feature() {
    let scale = |suppressed| {
        json!({"id": 3, "name": "Scale", "type": "scale", "bodies": ["Body1"],
            "origin": [0.0, 0.0, 0.0], "factor": "2", "suppressed": suppressed})
    };
    let design = |change: Vec<Value>, plane| {
        let mut features = plate();
        features.extend(change);
        features.extend(split_top(plane));
        read(features)
    };
    assert!(write(&design(vec![scale(true)], 4)).is_ok());
    let removed = json!({"id": 4, "name": "Remove", "type": "remove", "bodies": ["Body1"]});
    for ir in [
        design(vec![scale(false)], 4),
        design(vec![block(3, "new_body"), removed], 5),
    ] {
        let reason = refusal(write(&ir));
        assert!(reason.contains("lineage is unavailable"), "{reason}");
    }
}

#[test]
fn a_deleted_body_does_not_stop_a_feature_on_the_body_that_remains() {
    let mut features = plate();
    features.extend([
        block(3, "new_body"),
        json!({"id": 4, "name": "Remove", "type": "remove", "bodies": ["Body1"]}),
        block(5, "cut"),
    ]);
    assert_eq!(records(features)[4]["operation"], "cut");
}

#[test]
fn a_copied_body_takes_the_next_body_name() {
    let design = |suppressed: bool| {
        let mut features = plate();
        features.extend([
            json!({"id": 3, "name": "Copy", "type": "move", "bodies": ["Body1"], "copy": true,
                "translate": ["50 mm", "0 mm", "0 mm"], "suppressed": suppressed}),
            block(4, "new_body"),
        ]);
        read(features)
    };
    assert!(write(&design(true)).is_ok());
    let reason = refusal(write(&design(false)));
    assert!(reason.contains("body counter is unavailable"), "{reason}");
}

fn pin_pattern(layout: &Value) -> CadIr {
    let path = rectangle(
        1,
        "Path",
        &json!({"type": "origin", "name": "XY"}),
        [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]],
    );
    read(vec![
        path,
        json!({"id": 2, "name": "Pin", "type": "cylinder", "base": [22.0, 0.0, 0.0],
            "axis": [0.0, 0.0, 1.0], "radius": "3 mm", "height": "5 mm", "operation": "new_body"}),
        json!({"id": 3, "name": "Pattern", "type": "pattern", "features": [2], "pattern": layout}),
    ])
}

fn layout_of(ir: &CadIr) -> &cadmpeg_ir::design::ops::shared::PatternLayout {
    ir.design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Pattern(pattern) => Some(&pattern.layout),
            _ => None,
        })
        .unwrap()
}

#[test]
fn a_centred_pattern_and_a_path_pattern_read_back_as_they_were() {
    use cadmpeg_ir::design::ops::shared::PatternLayout;
    let axis = json!([0.0, 0.0, 1.0]);
    for layout in [
        json!({"type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": "3", "spacing1": "8 mm",
            "alignment": "center", "dir2": [0.0, 1.0, 0.0], "count2": "2", "spacing2": "9 mm",
            "alignment2": "center"}),
        json!({"type": "circular", "origin": [0.0, 0.0, 0.0], "axis": axis, "count": "4",
            "angle": "90 deg", "alignment": "center"}),
        json!({"type": "path", "path_sketch": 1, "path": ["c1", "c2"], "count": "3",
            "spacing": "8 mm"}),
        json!({"type": "path", "path_sketch": 1, "path": ["c1", "c2"], "count": "3",
            "spacing": "20 mm", "extent": true}),
    ] {
        let first = pin_pattern(&layout);
        let again = design_ir(&write(&first).unwrap().0);
        match (layout_of(&first), layout_of(&again)) {
            (
                PatternLayout::Path { path, run, .. },
                PatternLayout::Path {
                    path: path_again,
                    run: run_again,
                    ..
                },
            ) => {
                assert_eq!(run, run_again);
                let picks = |path: &cadmpeg_ir::design::options::PathRef| match &path.picks {
                    Picks::Named(picks) => picks.as_slice().len(),
                    _ => panic!("named curves"),
                };
                assert_eq!(picks(path), 2);
                assert_eq!(picks(path_again), 2);
            }
            (first, again) => assert_eq!(first, again),
        }
    }
}

#[test]
fn a_body_pattern_whose_copies_stand_on_the_seed_is_refused() {
    let circular = |angle: &str| {
        json!({"type": "circular", "origin": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0],
            "count": "3", "angle": angle})
    };
    let linear = |count: &str, spacing: &str| {
        json!({"type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": count,
            "spacing1": spacing})
    };
    for layout in [circular("360 deg"), circular("40 deg"), linear("1", "0 mm")] {
        assert!(write(&pin_pattern(&layout)).is_ok(), "{layout}");
    }
    for layout in [
        circular("0 deg"),
        circular("400 deg"),
        linear("3", "0 mm"),
        linear("3", "1000000000 mm"),
    ] {
        let reason = refusal(write(&pin_pattern(&layout)));
        assert!(reason.contains("pattern"), "{layout}: {reason}");
    }
}

#[test]
fn a_refused_body_operation_names_its_cause() {
    use cadmpeg_ir::design::ops::body::{TransformBodies, TransformMode};
    let mut features = plate();
    features.push(
        json!({"id": 3, "name": "Move", "type": "move", "bodies": ["Body1"], "copy": false,
        "translate": ["5 mm", "0 mm", "0 mm"]}),
    );
    let moved = read(features);
    let edits: [fn(&mut TransformBodies); 4] = [
        |op| op.bodies.at = Anchor::Current,
        |op| op.bodies.picks = Picks::Unread,
        |op| {
            op.mode = Some(TransformMode::Copy {
                count: Some(Dimension::Literal(3)),
                divisions: None,
            });
        },
        |op| {
            op.native_options.insert(
                cadmpeg_ir::codec_name!("test:option"),
                cadmpeg_ir::design::options::NativeOption::Bool(Dimension::Literal(true)),
            );
        },
    ];
    let reasons: BTreeSet<String> = edits
        .into_iter()
        .map(|edit| {
            let mut ir = moved.clone();
            let FeatureOperation::TransformBodies(op) =
                &mut design_feature(&mut ir, "Move").definition.operation
            else {
                panic!("a move")
            };
            edit(op);
            refusal(write(&ir))
        })
        .collect();
    assert_eq!(reasons.len(), 4, "{reasons:?}");
}

fn design_feature<'a>(ir: &'a mut CadIr, name: &str) -> &'a mut Feature {
    ir.design
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap()
}

#[test]
fn a_combine_takes_bodies_as_every_body_operation_does() {
    let mut features = plate();
    features.extend([
        block(3, "new_body"),
        json!({"id": 4, "name": "Combine", "type": "combine", "target": "Body1",
            "tools": ["Body2"], "operation": "join", "keep_tools": false}),
    ]);
    let ir = read(features.clone());
    assert_eq!(write(&ir).unwrap().0["features"][3]["type"], "combine");
    let mut current = ir;
    let FeatureOperation::Combine(combine) =
        &mut design_feature(&mut current, "Combine").definition.operation
    else {
        panic!("a combine")
    };
    combine.tools.at = Anchor::Current;
    refusal(write(&current));
}

#[test]
fn a_primitive_keeps_the_bodies_that_it_changes() {
    let mut features = plate();
    let mut cut = block(4, "cut");
    cut["targets"] = json!(["Body1"]);
    features.extend([block(3, "new_body"), cut]);
    let records = records(features);
    assert_eq!(records[3]["operation"], "cut");
    assert_eq!(records[3]["targets"], json!(["Body1"]));
}

/// `SolidCraft` chooses the bodies of a cut that states no `targets`, so only a
/// source that states none may be written so.
#[test]
fn a_cut_whose_target_bodies_did_not_read_is_refused() {
    let cut = |targets: Option<Value>| {
        let mut cut = block(4, "cut");
        if let Some(targets) = targets {
            cut["targets"] = targets;
        }
        let mut features = plate();
        features.extend([block(3, "new_body"), cut]);
        read(features)
    };
    let unstated = write(&cut(None)).unwrap().0;
    assert_eq!(unstated["features"][3].get("targets"), None);
    refusal(write(&cut(Some(json!(["Renamed"])))));
    let mut current = cut(None);
    let FeatureOperation::Primitive(primitive) =
        &mut design_feature(&mut current, "Block4").definition.operation
    else {
        panic!("a primitive")
    };
    let Some(Boolean::Apply { targets, .. }) = &mut primitive.output.boolean else {
        panic!("a cut")
    };
    *targets = Some(Targets::unread(Anchor::Current));
    refusal(write(&current));
}

#[test]
fn a_full_sphere_is_written_in_every_orientation() {
    let mut ir = read(vec![
        json!({"id": 1, "name": "Ball", "type": "sphere", "center": [1.0, 2.0, 3.0],
            "radius": "4 mm", "operation": "new_body"}),
    ]);
    let FeatureOperation::Primitive(ball) =
        &mut design_feature(&mut ir, "Ball").definition.operation
    else {
        panic!("a primitive")
    };
    let mut frame = design::frame(UnitVector3::Y_AXIS);
    frame.origin = point3(1.0, 2.0, 3.0);
    ball.placement = Some(construction(Vec::new(), Some(frame)));
    let records = write(&ir).unwrap().0;
    assert_eq!(records["features"][0]["type"], "sphere");
    assert_eq!(records["features"][0]["center"], json!([1.0, 2.0, 3.0]));
}

#[test]
fn a_new_body_takes_its_name_from_the_feature_that_made_it() {
    use cadmpeg_ir::design::names::NameEntry;
    use cadmpeg_ir::design::ops::body::{DeleteBodies, Retention};
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
    );
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 10.0);
    let unproduced = ir.geometry.bodies[0].clone();
    let mut made = unproduced.clone();
    made.id = "synthetic:test:body#made".try_into().unwrap();
    let mut delta = StateDelta::default();
    delta.names.insert(
        EntityRef::Body(made.id.clone()),
        Some(NameEntry {
            name: Some(TopoName::Generated {
                kind: NameKind::Body,
                feature: design::feature_id("Extrude"),
                role: Some(GenerationRole::Body),
                generator: None,
                index: Some(0),
            }),
            ..NameEntry::new()
        }),
    );
    delta.records.bodies = vec![unproduced.clone(), made.clone()];
    ir.design.evaluations.push(Evaluation {
        content: Some(StateContent {
            base: StateBase::Empty,
            delta,
        }),
        ..Evaluation::new(
            "synthetic:test:evaluation#extrude".try_into().unwrap(),
            ir.design.scopes[0].definition.clone(),
            Evaluated::State(Position::After(Member::Feature(design::feature_id(
                "Extrude",
            )))),
            EvaluationStatus::Current,
        )
    });
    let delete = |id| {
        let mut ir = ir.clone();
        let mut pick = Picked::new(PickTarget::Native { within: None });
        pick.resolved = Some(vec![EntityRef::Body(id)]);
        let mut bodies = design::picked(PickTarget::Native { within: None });
        bodies.picks = Picks::Named(Members::new(vec![pick]).unwrap());
        design::push_feature(
            &mut ir,
            "Remove",
            FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
                retain: Some(Retention::DeleteSelected),
                ..DeleteBodies::new(bodies)
            })),
        );
        document(&ir, Encoding::Json, None)
    };
    let written = delete(made.id).unwrap().0;
    assert_eq!(written["features"][2]["bodies"][0], "Body1");
    refusal(delete(unproduced.id));
}

#[test]
fn a_suppressed_import_takes_no_body_name() {
    use cadmpeg_ir::design::feature::StoredOrigin;
    let mut ir = design::cube();
    let body = ir.geometry.bodies[0].id.clone();
    design::push_feature(
        &mut ir,
        "Import",
        FeatureOperation::Stored {
            bodies: Some(vec![body]),
            tessellations: Vec::new(),
            origin: StoredOrigin::Base {},
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
    );
    design::feature(&mut ir, "Import").suppressed = Some(Dimension::Literal(true));
    ir.design.evaluations.push(Evaluation {
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records: ir.geometry.clone(),
                ..Default::default()
            },
        }),
        ..Evaluation::new(
            "synthetic:test:evaluation#import".try_into().unwrap(),
            ir.design.scopes[0].definition.clone(),
            Evaluated::State(Position::After(Member::Feature(design::feature_id(
                "Import",
            )))),
            EvaluationStatus::Current,
        )
    });
    let pad = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&pad),
    );
    design::push_extrusion(&mut ir, "Boss", "Sketch", Boolean::NewBody, 10.0);
    cut_of(&mut ir, "Cut", "Sketch", "Boss", 2.0);
    let written = write(&ir).unwrap().0;
    assert_eq!(feature(&written, "Import")["suppressed"], true);
    assert_eq!(feature(&written, "Cut")["targets"], json!(["Body1"]));
}

#[test]
fn a_write_resolves_states_within_the_limits_of_its_caller() {
    let ir = crate::integration_tests::sketch_writer::dependency_cut_ir();
    let arena = DecodeArena::new();
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_state_chain_depth: 0,
            ..ResourceLimits::default()
        },
    };
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let written = super::super::build_document(
        &ctx,
        &ir,
        Encoding::Json,
        Some(super::super::super::import::test_step_exporter),
    );
    assert!(matches!(written, Err(CodecError::ResourceLimit(_))));
}

#[test]
fn each_feature_that_moves_the_cut_is_named() {
    let mut ir = crate::integration_tests::sketch_writer::dependency_cut_ir();
    ir.design.features[2].definition.operation = ir.design.features[0].definition.operation.clone();
    let mut later = ir.design.evaluations[0].clone();
    later.id = "synthetic:test:evaluation#later".try_into().unwrap();
    later.of = Evaluated::State(Position::After(Member::Feature(
        ir.design.features[2].id.clone(),
    )));
    ir.design.evaluations.push(later);
    let (written, _, _, _, losses) = write(&ir).unwrap();
    assert_eq!(written["features"].as_array().unwrap().len(), 1);
    assert_eq!(
        codes(&losses, SolidcraftLossCode::WriterHistoryStepFallback),
        2
    );
}

#[test]
fn an_unstated_edge_set_after_a_refused_feature_does_not_fail_the_export() {
    // The first feature has no serializer and the stored state follows it.
    // A cut there leaves the fillet, whose edge set nothing states.
    let mut ir = crate::integration_tests::sketch_writer::dependency_cut_ir();
    ir.design.features.truncate(1);
    let cadmpeg_ir::design::container::Container::Ordered { members, .. } =
        &mut ir.design.containers[0]
    else {
        panic!()
    };
    members.truncate(1);
    let edge = ir.geometry.edges[0].id.to_string();
    let fillet: FeatureOperation = cadmpeg_core::serde_erase::json::from_value(json!({
        "kind": "fillet",
        "value": {
            "sets": [{
                "kind": "edges",
                "edges": {"at": {"kind": "input"}, "picks": {"kind": "rule", "value": {
                    "terms": [{
                        "rule": {"kind": "native", "value": "f3d:operand_group"},
                        "seeds": [{
                            "target": {"kind": "native", "value": {}},
                            "resolved": [{"kind": "edge", "value": edge}]
                        }]
                    }],
                    "excluded": []
                }}},
                "section": {"size": {"kind": "radius",
                    "value": {"kind": "literal", "value": 1.0}}},
                "hold": [null, null]
            }],
            "controls": {"corners": [], "limits": [], "transitions": []},
            "native_options": {},
            "source_settings": {}
        }
    }))
    .unwrap();
    design::push_feature(&mut ir, "Fillet", fillet);
    ir.design.scopes[0].current.clear();
    let (output, _, imported, _, losses) = write(&ir).unwrap();
    assert!(imported);
    assert_eq!(output["features"][1]["type"], "fillet");
    assert_eq!(
        codes(&losses, SolidcraftLossCode::WriterSelectionPartial),
        1
    );
}

#[test]
fn a_joint_option_without_a_record_is_reported() {
    let snap = json!({"type": "frame", "origin": [0, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]});
    let mut ir = design_ir(&json!({
        "format": "solidcraft/87", "name": "Pair", "units": "mm", "params": [], "features": [],
        "components": [{"id": 1, "name": "Part", "parent": 0}],
        "occurrences": [{"id": 1, "component": 1, "parent": 0}, {"id": 2, "component": 1, "parent": 0}],
        "assembly": {"joints": [{"id": 1, "name": "Joint", "kind": "cylindrical", "values": [0.25, 7.0],
            "a": {"occurrence": 1, "snap": snap}, "b": {"occurrence": 2, "snap": snap}}]}
    }));
    let options = |ir: &CadIr| {
        codes(
            &write(ir).unwrap().4,
            SolidcraftLossCode::WriterJointOptionOmitted,
        )
    };
    assert_eq!(options(&ir), 0);
    let FeatureOperation::Joint(joint) = &mut design_feature(&mut ir, "Joint").definition.operation
    else {
        panic!("a joint")
    };
    joint
        .native_options
        .remove(&cadmpeg_ir::codec_name!("solidcraft:distance"));
    assert_eq!(options(&ir), 1);
}

#[test]
fn a_refused_joint_names_its_cause() {
    use cadmpeg_ir::design::construction::FrameAxis;
    use cadmpeg_ir::design::ops::shared::{Joint, JointKind, JointMotion};
    let snap = json!({"type": "frame", "origin": [0, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]});
    let ir = design_ir(&json!({
        "format": "solidcraft/87", "name": "Pair", "units": "mm", "params": [], "features": [],
        "components": [{"id": 1, "name": "Part", "parent": 0}],
        "occurrences": [{"id": 1, "component": 1, "parent": 0}, {"id": 2, "component": 1, "parent": 0}],
        "assembly": {"joints": [{"id": 1, "name": "Joint", "kind": "revolute",
            "a": {"occurrence": 1, "snap": snap}, "b": {"occurrence": 2, "snap": snap}}]}
    }));
    let edits: [fn(&mut Joint); 3] = [
        |joint| joint.kind = JointKind::Concentric,
        |joint| {
            let JointKind::Motion { motion, .. } = &mut joint.kind else {
                panic!("a motion")
            };
            *motion = JointMotion::Revolute { axis: FrameAxis::X };
        },
        |joint| {
            let JointKind::Motion { offset, .. } = &mut joint.kind else {
                panic!("a motion")
            };
            offset.z = Some(Dimension::Parameter(
                "synthetic:test:parameter#gap".try_into().unwrap(),
            ));
        },
    ];
    let reasons: BTreeSet<String> = edits
        .into_iter()
        .map(|edit| {
            let mut ir = ir.clone();
            let FeatureOperation::Joint(joint) =
                &mut design_feature(&mut ir, "Joint").definition.operation
            else {
                panic!("a joint")
            };
            edit(joint);
            refusal(write(&ir))
        })
        .collect();
    assert_eq!(reasons.len(), 3, "{reasons:?}");
}

fn cached_design(edit: impl FnOnce(&mut Value)) -> CadIr {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    let decoded = crate::SolidcraftCodec
        .decode(
            &mut Cursor::new(crate::test_support::cached_design_editing(edit)),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    cadmpeg_test_support::EditableDecodeResult::from(decoded)
        .ir()
        .clone()
}

/// The looks that the written document states, what the writer says of the
/// appearance arenas, and the count of the reports of omitted looks.
fn looks(ir: &CadIr) -> (Value, ArenaDisposition, usize) {
    let body = exported(
        ir,
        Encoding::Json,
        super::super::super::import::test_step_exporter,
    );
    let document: Value = cadmpeg_core::serde_erase::json::from_slice(&body.bytes).unwrap();
    let ArenaCoverage::Declared(coverage) = body.coverage else {
        panic!("declared arenas")
    };
    assert_eq!(coverage.appearances, coverage.appearance_bindings);
    (
        document["appearances"].clone(),
        coverage.appearances,
        codes(&body.losses, SolidcraftLossCode::WriterLookOmitted),
    )
}

#[test]
fn a_material_and_an_unbound_appearance_are_not_called_written() {
    let red = json!({"name": "Red", "color": [255, 0, 0], "opacity": 1.0});
    let steel = json!({"Body1": "Steel"});
    let material = cached_design(|document| document["materials"] = steel.clone());
    let both = cached_design(|document| {
        document["materials"] = steel.clone();
        document["appearances"] = json!({"bodies": {"Body1": red}});
    });
    let mut unbound = cached_design(|document| {
        document["appearances"] = json!({"bodies": {"Body1": red}});
    });
    unbound.model.appearance_bindings.clear();
    for ir in [material, both, unbound] {
        assert_eq!(ir.model.appearances.len(), 1);
        assert_eq!(looks(&ir).1, ArenaDisposition::Omitted);
    }
}

#[test]
fn a_hole_whose_face_or_body_name_does_not_read_stays_on_its_body() {
    for (face, body) in [("F1:+z", "Body1"), ("F1:+z", "Main"), ("F1:top", "Body1")] {
        let hole = json!({"id": 2, "name": "Hole", "type": "hole", "position": [102.0, 2.0, 5.0],
            "direction": [0.0, 0.0, -1.0], "diameter": "1 mm", "depth": "2 mm",
            "hole": {"type": "simple"}, "face_names": [face], "body": body});
        let records = records(vec![block(1, "new_body"), hole]);
        assert_eq!(records[0]["type"], "box", "{face} {body}");
        assert_eq!(records[1]["type"], "hole", "{face} {body}");
        assert_eq!(records[1]["body"], "Body1", "{face} {body}");
    }
}

#[test]
fn a_look_is_written_on_its_body_and_on_its_named_face() {
    use cadmpeg_ir::design::names::{NameEntry, NameTable};
    let red = json!({"name": "Red", "color": [255, 0, 0], "opacity": 1.0});
    let decoded = |faces: Value| {
        cached_design(|document| {
            document["appearances"] = json!({"bodies": {"Body1": red}, "faces": faces});
        })
    };

    let (written, coverage, omitted) = looks(&decoded(json!([])));
    assert_eq!(written["bodies"]["Body1"]["color"], json!([255, 0, 0]));
    assert_eq!((coverage, omitted), (ArenaDisposition::Written, 0));

    let ir = decoded(
        json!([{"body": "Body1", "point": [10.0, 0.0, 2.0], "name": "F2:side",
        "look": {"name": "Blue", "color": [0, 0, 255], "opacity": 0.5}}]),
    );
    // The writer states each feature of the design, so the feature that
    // names the face is a written one.
    let (written, coverage, omitted) = looks(&ir);
    let [record] = written["faces"].as_array().unwrap().as_slice() else {
        panic!("one face look")
    };
    assert_eq!(record["body"], "Body1");
    assert_eq!(record["name"], "F2:side");
    assert_eq!(record["look"]["color"], json!([0, 0, 255]));
    assert_eq!((coverage, omitted), (ArenaDisposition::Written, 0));

    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
    );
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 1.0);
    let extrude = design::feature_id("Extrude");
    ir.geometry.faces[0].color = Some(Color::new(0.0, 0.0, 1.0, 1.0).unwrap());
    let face = ir.geometry.faces[0].id.clone();
    let mut names = ir.design.names.entries().clone();
    names.insert(
        EntityRef::Face(face),
        NameEntry {
            name: Some(TopoName::Generated {
                kind: NameKind::Face,
                feature: extrude,
                role: Some(GenerationRole::End),
                generator: None,
                index: None,
            }),
            ..NameEntry::new()
        },
    );
    ir.design.names = NameTable::from(names);
    let (written, coverage, omitted) = looks(&ir);
    let [record] = written["faces"].as_array().unwrap().as_slice() else {
        panic!("one face look")
    };
    assert_eq!(record["body"], "Body1");
    assert_eq!(record["name"], "F2:top");
    assert_eq!(record["look"]["color"], json!([0, 0, 255]));
    assert_eq!((coverage, omitted), (ArenaDisposition::Written, 0));
}

#[test]
fn full_primitives_without_explicit_angular_ranges_write_live() {
    use cadmpeg_ir::design::ops::shared::RadialDimension;
    use cadmpeg_ir::design::ops::swept::Primitive;
    use cadmpeg_ir::scalar::PositiveLength;
    let ir = design::cube();
    let len = |v: f64| Some(Dimension::Literal(PositiveLength::new(v).unwrap()));
    let rad = |v: f64| {
        Some(RadialDimension::Radius(Dimension::Literal(
            PositiveLength::new(v).unwrap(),
        )))
    };
    let nrad = |v: f64| {
        Some(RadialDimension::Radius(Dimension::Literal(
            cadmpeg_ir::scalar::NonNegativeLength::new(v).unwrap(),
        )))
    };
    let shapes = [
        (
            "cylinder",
            PrimitiveShape::Cylinder {
                radius: rad(5.0),
                height: len(10.0),
                angle: None,
            },
        ),
        (
            "cone",
            PrimitiveShape::Cone {
                radii: [nrad(5.0), nrad(2.0)],
                height: len(10.0),
                angle: None,
            },
        ),
        (
            "sphere",
            PrimitiveShape::Sphere {
                radius: rad(5.0),
                latitudes: None,
                longitude: None,
            },
        ),
        (
            "torus",
            PrimitiveShape::Torus {
                radii: [rad(10.0), rad(2.0)],
                latitudes: None,
                longitude: None,
            },
        ),
    ];
    for (kind, shape) in shapes {
        let mut model = ir.clone();
        let feature_id = design::feature_id("Prim");
        let output = cadmpeg_ir::design::options::SolidOutput {
            boolean: Some(Boolean::NewBody),
            ..cadmpeg_ir::design::options::SolidOutput::new()
        };
        let feature = cadmpeg_ir::design::feature::Feature::new(
            feature_id.clone(),
            cadmpeg_ir::design::feature::FeatureDefinition::new(FeatureOperation::Primitive(
                Box::new(Primitive::new(shape, output)),
            )),
        );
        model.design.features.push(feature);
        if let cadmpeg_ir::design::container::Container::Ordered { members, .. } =
            &mut model.design.containers[0]
        {
            members.push(Member::Feature(feature_id));
        }
        let doc = write(&model).unwrap_or_else(|err| panic!("{kind}: {err}"));
        assert_eq!(doc.0["features"][0]["type"], kind, "{kind}");
    }
}

#[test]
fn fully_frozen_history_does_not_report_features_as_written() {
    let mut ir = design::cube();
    let feature_id = design::feature_id("Unsupported");
    let feature = cadmpeg_ir::design::feature::Feature::new(
        feature_id.clone(),
        cadmpeg_ir::design::feature::FeatureDefinition::new(FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("other:feature"),
            marker: None,
            geometry: None,
            native_options: cadmpeg_ir::design::options::NativeOptions::new(),
            source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
        }),
    );
    ir.design.features.push(feature);
    if let cadmpeg_ir::design::container::Container::Ordered { members, .. } =
        &mut ir.design.containers[0]
    {
        members.push(Member::Feature(feature_id));
    }
    let body = exported(
        &ir,
        Encoding::Json,
        super::super::super::import::test_step_exporter,
    );
    let ArenaCoverage::Declared(arenas) = body.coverage else {
        panic!("expected declared coverage");
    };
    assert_ne!(arenas.design.features, ArenaDisposition::Written);
    assert_ne!(arenas.design.scopes, ArenaDisposition::Written);
    assert_ne!(arenas.design.containers, ArenaDisposition::Written);
}

#[test]
fn history_free_sheet_body_writes_step_import() {
    let mut ir = design::cube();
    ir.geometry.bodies[0].kind = BodyKind::Sheet;
    let doc = write(&ir).expect("sheet body should write as STEP import");
    assert_eq!(doc.0["features"][0]["type"], "import");
}

#[test]
fn inactive_constraint_names_the_omitted_constraint() {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
    );
    let l0 =
        cadmpeg_ir::design::ops::sketch::Operand::Entity(ir.design.sketch_entities[0].id.clone());
    let l1 =
        cadmpeg_ir::design::ops::sketch::Operand::Entity(ir.design.sketch_entities[1].id.clone());
    design::push_constraint(
        &mut ir,
        "Sketch",
        "c_inactive",
        cadmpeg_ir::design::ops::sketch::SketchRelation::Perpendicular {
            a: l0.clone(),
            b: l1.clone(),
        },
    );
    design::push_constraint(
        &mut ir,
        "Sketch",
        "c_active",
        cadmpeg_ir::design::ops::sketch::SketchRelation::Parallel { a: l0, b: l1 },
    );
    assert!(ir.design.sketch_constraints.len() >= 2);
    let inactive_id = ir.design.sketch_constraints[0].id.clone();
    ir.design.sketch_constraints[0].active = Some(Dimension::Literal(false));
    let body = exported(
        &ir,
        Encoding::Json,
        super::super::super::import::test_step_exporter,
    );
    assert!(
        body.losses
            .iter()
            .any(|loss| loss.message.contains(inactive_id.as_str())),
        "inactive constraint {inactive_id} not named in losses: {:?}",
        body.losses
    );
    let ArenaCoverage::Declared(arenas) = body.coverage else {
        panic!("declared coverage");
    };
    assert_eq!(arenas.design.sketch_constraints, ArenaDisposition::Reported);
}

#[test]
fn a_mirror_referencing_a_preceding_datum_plane_writes_a_construction_plane_ref() {
    use cadmpeg_ir::design::construction::{Construction, ConstructionInput};
    use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
    use cadmpeg_ir::design::ops::shared::{MirrorLayout, PatternLayout};
    use cadmpeg_ir::design::selection::{Anchor, Picked, Selection};

    let mut features = plate();
    features.push(json!({"id": 3, "name": "MirrorPlane", "type": "construction_plane",
        "plane": {"type": "offset", "base": {"type": "origin", "name": "XZ"}, "distance": "10 mm"}}));
    let mut ir = read(features);
    let body_id = ir.design.features[1].id.clone();
    let plane_id = ir.design.features[2].id.clone();
    let datum = PickTarget::Datum {
        feature: plane_id,
        part: None,
    };
    let mirror_plane = Construction::new(
        vec![ConstructionInput::coincident(
            Selection::named(Anchor::Input, vec![Picked::new(datum)]).unwrap(),
        )],
        None,
    );
    let mirror = cadmpeg_ir::design::feature::Feature::new(
        FeatureId::mint("solidedge:design:feature#mirror").unwrap(),
        cadmpeg_ir::design::feature::FeatureDefinition::new(FeatureOperation::Pattern(Box::new(
            Pattern::new(
                PatternSeeds::Features {
                    features: Selection::named(
                        Anchor::Input,
                        vec![Picked::new(PickTarget::FeatureResult(body_id))],
                    )
                    .unwrap(),
                    method: None,
                },
                PatternLayout::Mirror(MirrorLayout::new(mirror_plane)),
                PatternInstances::Implicit(Vec::new()),
            ),
        ))),
    );
    let mirror_id = mirror.id.clone();
    ir.design.features.push(mirror);
    if let Some(Container::Ordered { members, .. }) = ir.design.containers.first_mut() {
        members.push(Member::Feature(mirror_id));
    }
    let built = write(&ir).unwrap().0["features"].take();
    let datum_id = built[2]["id"].clone();
    assert_eq!(built[2]["type"], "construction_plane");
    assert_eq!(built[3]["type"], "mirror");
    assert_eq!(
        built[3]["plane"],
        json!({"type": "construction", "feature": datum_id})
    );
}

#[test]
fn a_mirror_referencing_a_flipped_offset_datum_plane_writes_a_construction_plane_ref() {
    use cadmpeg_ir::design::construction::{
        Construction, ConstructionInput, InputReference, InputRole, PlaneValue, PostStep, Relation,
        ScalarDimension, Subject,
    };
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
    use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
    use cadmpeg_ir::design::ops::shared::{MirrorLayout, PatternLayout};
    use cadmpeg_ir::design::selection::{Anchor, Picked, PrincipalEntity, Selection};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::{FinitePoint3, Length, UnitVector3};

    let mut ir = read(plate());
    let body_id = ir.design.features[1].id.clone();
    let plane_id = FeatureId::mint("solidedge:design:feature#flipped-plane").unwrap();
    let offset_plane = Construction {
        inputs: vec![ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Offset,
            }),
            reference: Some(InputReference::Picks(
                Selection::named(
                    Anchor::Input,
                    vec![Picked::new(PickTarget::Principal {
                        entity: PrincipalEntity::XzPlane,
                        container: None,
                    })],
                )
                .unwrap(),
            )),
            value: Some(ScalarDimension::Length(Dimension::Literal(
                Length::new(10.0).unwrap(),
            ))),
            ..ConstructionInput::new()
        }],
        after: vec![PostStep::Flip(Dimension::Literal(true))],
        resolved: Some(PlaneValue {
            origin: FinitePoint3::new(Point3::new(0.0, 10.0, 0.0)).unwrap(),
            normal: UnitVector3::Y_AXIS.reversed(),
            x_axis: UnitVector3::X_AXIS,
        }),
        ..Construction::default()
    };
    let datum_feature = cadmpeg_ir::design::feature::Feature::new(
        plane_id.clone(),
        cadmpeg_ir::design::feature::FeatureDefinition::new(FeatureOperation::Datum(Box::new(
            Datum::new(DatumElement::Plane(offset_plane)),
        ))),
    );
    let mirror_plane = Construction::new(
        vec![ConstructionInput::coincident(
            Selection::named(
                Anchor::Input,
                vec![Picked::new(PickTarget::Datum {
                    feature: plane_id.clone(),
                    part: None,
                })],
            )
            .unwrap(),
        )],
        None,
    );
    let mirror = cadmpeg_ir::design::feature::Feature::new(
        FeatureId::mint("solidedge:design:feature#flipped-mirror").unwrap(),
        cadmpeg_ir::design::feature::FeatureDefinition::new(FeatureOperation::Pattern(Box::new(
            Pattern::new(
                PatternSeeds::Features {
                    features: Selection::named(
                        Anchor::Input,
                        vec![Picked::new(PickTarget::FeatureResult(body_id))],
                    )
                    .unwrap(),
                    method: None,
                },
                PatternLayout::Mirror(MirrorLayout::new(mirror_plane)),
                PatternInstances::Implicit(Vec::new()),
            ),
        ))),
    );
    let mirror_id = mirror.id.clone();
    ir.design.features.push(datum_feature);
    ir.design.features.push(mirror);
    if let Some(Container::Ordered { members, .. }) = ir.design.containers.first_mut() {
        members.push(Member::Feature(plane_id));
        members.push(Member::Feature(mirror_id));
    }
    let built = write(&ir).unwrap().0["features"].take();
    let datum_id = built[2]["id"].clone();
    assert_eq!(built[2]["type"], "construction_plane");
    assert_eq!(
        built[2]["plane"],
        json!({
            "type": "flipped",
            "base": {"type": "offset", "base": {"type": "origin", "name": "XZ"}, "distance": "10 mm"}
        })
    );
    assert_eq!(built[3]["type"], "mirror");
    assert_eq!(
        built[3]["plane"],
        json!({"type": "construction", "feature": datum_id})
    );
}
