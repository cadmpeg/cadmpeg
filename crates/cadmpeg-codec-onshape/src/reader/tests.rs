// SPDX-License-Identifier: Apache-2.0
use super::{archive, id, part_bodies, part_studio_bodies, topology, Model};
use crate::test_support::{fixture, Report};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde_json::Value;
use std::io::{Cursor, Read, Write};

#[test]
fn part_studio_flattening_keeps_occurrences_referenced_in_design() {
    use cadmpeg_ir::design::configuration::{Arrangement, ArrangementAppearance, Overrides};
    use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
    use cadmpeg_ir::design::evaluation::{
        CurrentState, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
    };
    use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::design::ids::{
        ArrangementId, ContainerId, EvaluationId, FeatureId, ParameterId,
    };
    use cadmpeg_ir::design::names::CodecName;
    use cadmpeg_ir::design::ops::assembly::RigidGroup;
    use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
    use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
    use cadmpeg_ir::design::refs::{Evaluated, Position};
    use cadmpeg_ir::design::scope::DesignScope;
    use cadmpeg_ir::design::selection::{
        Anchor, DefinitionRef, OccurrencePath, PickContext, PickTarget, Picked, Selection,
    };
    use cadmpeg_ir::transform::Transform;

    let cases = [
        "scopes.current.poses",
        "evaluations.content.delta.poses",
        "arrangements.appearances.path",
        "pick_context.in_context.own",
        "pick_context.in_context.target",
        "parameter_ref.through",
        "assembly.rigid_group.members",
    ];
    for case in cases {
        let mut model = rooted_two_part_studio();
        let root_id = model.ir.model.product_definitions[2].id.clone();
        let child = model.ir.model.occurrences[0].id.clone();
        let path: OccurrencePath = [child].into_iter().collect();
        let container_id = ContainerId::mint("synthetic:test:container#0").unwrap();
        let feature_id = FeatureId::mint("synthetic:test:feature#0").unwrap();
        let param_id = ParameterId::mint("synthetic:test:parameter#0").unwrap();
        let def_ref = DefinitionRef::new(root_id.clone());
        let make_feature = |operation| Feature {
            component: Some(root_id.clone()),
            ..Feature::new(feature_id.clone(), FeatureDefinition::new(operation))
        };
        match case {
            "scopes.current.poses" => {
                let mut scope = DesignScope::new(root_id.clone());
                let mut current =
                    CurrentState::new(Position::Start(container_id), EvaluationStatus::Current);
                current.poses.insert(path, Transform::identity());
                scope.current.push(current);
                model.ir.design.scopes.push(scope);
            }
            "evaluations.content.delta.poses" => {
                let mut delta = StateDelta::default();
                delta.poses.insert(path, Some(Transform::identity()));
                let mut evaluation = Evaluation::new(
                    EvaluationId::mint("synthetic:test:evaluation#0").unwrap(),
                    root_id.clone(),
                    Evaluated::State(Position::Start(container_id)),
                    EvaluationStatus::Current,
                );
                evaluation.content = Some(StateContent {
                    base: StateBase::Empty,
                    delta,
                });
                model.ir.design.evaluations.push(evaluation);
            }
            "arrangements.appearances.path" => {
                model.ir.design.arrangements.push(Arrangement {
                    appearances: vec![ArrangementAppearance::new(path)],
                    ..Arrangement::new(
                        ArrangementId::mint("synthetic:test:arrangement#0").unwrap(),
                        root_id.clone(),
                        Overrides::default(),
                    )
                });
            }
            "pick_context.in_context.own" | "pick_context.in_context.target" => {
                let (own, target) = if case == "pick_context.in_context.own" {
                    (Some(path), None)
                } else {
                    (None, Some(path))
                };
                let mut pick = Picked::new(PickTarget::Feature(feature_id.clone()));
                pick.context = Some(PickContext::InContext {
                    assembly: def_ref,
                    own,
                    target,
                });
                let codec = cadmpeg_ir::codec_id!("test");
                let mut opts = NativeOptions::new();
                opts.insert(
                    CodecName::new(&codec, "pick").unwrap(),
                    NativeOption::Selection(Selection::one(Anchor::Current, pick)),
                );
                let op = FeatureOperation::Native {
                    kind: CodecName::new(&codec, "native").unwrap(),
                    marker: None,
                    geometry: None,
                    native_options: opts,
                    source_settings: NativeOptions::new(),
                };
                let feature = make_feature(op);
                model.ir.design.features.push(feature);
            }
            "parameter_ref.through" => {
                let mut pref = ParameterRef::new(RefTarget::Parameter(param_id.clone()));
                pref.through = Some(path);
                let mut param = DesignParameter::driven(
                    param_id,
                    root_id.clone(),
                    feature_id,
                    cadmpeg_ir::design::units::Quantity::LENGTH,
                    None,
                );
                param.definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(
                    Node::Reference(pref),
                )));
                model.ir.design.parameters.push(param);
            }
            "assembly.rigid_group.members" => {
                let mut group = RigidGroup::new();
                group.members.insert(path);
                let op = FeatureOperation::RigidGroup(Box::new(group));
                let feature = make_feature(op);
                model.ir.design.features.push(feature);
            }
            other => panic!("unexpected case: {other}"),
        }
        let before = model.ir.clone();
        part_studio_bodies(&mut model);
        assert_eq!(model.ir, before, "{case}");
    }
}

fn with_parts(states: &[(usize, &[(&str, &str)])]) -> Vec<u8> {
    let fixture: &[u8] = &fixture("revolve");
    let mut archive = zip::ZipArchive::new(Cursor::new(fixture)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for i in 0..archive.len() {
        let mut member = archive.by_index(i).unwrap();
        let name = member.name().unwrap().into_owned();
        if name.contains("/bodydetails/") {
            continue;
        }
        let mut bytes = Vec::new();
        member.read_to_end(&mut bytes).unwrap();
        output.start_file(name.as_str(), options).unwrap();
        output.write_all(&bytes).unwrap();
    }
    for (ordinal, parts) in states {
        let bodies: Vec<Value> = parts
            .iter()
            .map(|(id, name)| json!({"id": id, "type": "SOLID", "properties": {"name": name}}))
            .collect();
        output
            .start_file(
                format!("partstudios/studio/bodydetails/{ordinal}.json"),
                options,
            )
            .unwrap();
        output
            .write_all(
                json!({"bodies": bodies, "microversionId": {"theId": "synthetic-microversion"}})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
    }
    let indices: Vec<usize> = states.iter().map(|(ordinal, _)| *ordinal).collect();
    output
        .start_file("partstudios/studio/bodydetails/index.json", options)
        .unwrap();
    output
        .write_all(json!(indices).to_string().as_bytes())
        .unwrap();
    output.finish().unwrap().into_inner()
}

fn bound_parts(states: &[(usize, &[(&str, &str)])], creators: &[usize]) -> Vec<usize> {
    let mut report = Report::default();
    let mut model = crate::test_support::read_bytes(
        std::path::Path::new("synthetic.onshape-bundle"),
        &fixture("revolve"),
        &mut report,
    )
    .unwrap();
    model.ir.geometry.bodies[0].name = Some("Part B".to_owned());
    let bytes = with_parts(states);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, view) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let bundle = archive::Bundle::open(&ctx, view).unwrap();
    let inputs = topology::Inputs::new(
        &bundle,
        "partstudios/studio",
        "synthetic-microversion",
        &[],
        &mut super::Report::default(),
    );
    let bound = part_bodies(creators, &inputs, &model, usize::MAX);
    assert!(bound
        .values()
        .flatten()
        .all(|body| *body == model.ir.geometry.bodies[0].id));
    bound.into_keys().collect()
}

#[test]
fn a_part_binds_to_the_feature_that_made_it_by_its_unique_name() {
    let states: [(usize, &[(&str, &str)]); 4] = [
        (0, &[]),
        (1, &[("a", "Part A")]),
        (2, &[("a", "Part A")]),
        (3, &[("a", "Part A"), ("b", "Part B")]),
    ];
    assert_eq!(bound_parts(&states, &[0, 2]), [2]);
    assert!(bound_parts(&states[..3], &[0, 2]).is_empty());
    let claimed: [(usize, &[(&str, &str)]); 4] = [
        (0, &[]),
        (1, &[("b", "Part B")]),
        (2, &[]),
        (3, &[("c", "Part B")]),
    ];
    assert!(bound_parts(&claimed, &[0, 2]).is_empty());

    let two: [(usize, &[(&str, &str)]); 2] = [(0, &[]), (1, &[("b", "Part B"), ("c", "Part C")])];
    assert_eq!(bound_parts(&two, &[0]), [0]);
}

fn two_part_studio(x: f64) -> Model {
    let mut report = Report::default();
    let model = crate::test_support::read_bytes(
        std::path::Path::new("synthetic.onshape-bundle"),
        &fixture("revolve"),
        &mut report,
    )
    .unwrap();
    let mut ir = model.ir.clone();
    let body = ir.geometry.bodies[0].id.as_str().to_owned();
    ir.geometry.bodies[0].name = None;
    ir.model.product_definitions = json::from_value(json!([
        {"id": "synthetic:test:component#first", "kind": "part", "label": "Part 1", "bodies": [body], "bom_properties": {}, "storage":{"kind":"embedded"}, "occurrences":[], "instance_bodies":[]},
        {"id": "synthetic:test:component#second", "kind": "part", "label": "Part 2", "bodies": [], "bom_properties": {}, "storage":{"kind":"embedded"}, "occurrences":[], "instance_bodies":[]},
    ]))
    .unwrap();
    let placed = |key: u32, definition: &str, x: f64| {
        json!({"id": format!("synthetic:test:occurrence#{key}"),
            "prototype": format!("synthetic:test:component#{definition}"),
            "overrides": [],
            "transform": [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]})
    };
    ir.model.occurrences =
        json::from_value(json!([placed(0, "first", 0.0), placed(1, "second", x)])).unwrap();
    ir.finalize();
    Model { ir, ..model }
}

#[test]
fn part_studio_parts_are_one_design_but_moved_parts_stay_placed() {
    let mut model = two_part_studio(0.0);
    part_studio_bodies(&mut model);
    assert!(model.ir.model.occurrences.is_empty());
    assert_eq!(model.ir.model.product_definitions.len(), 2);
    assert!(model.ir.model.occurrences.is_empty());
    assert_eq!(model.ir.geometry.bodies[0].name.as_deref(), Some("Part 1"));

    let mut moved = two_part_studio(30.0);
    part_studio_bodies(&mut moved);
    assert_eq!(moved.ir.model.occurrences.len(), 2);
    assert!(!moved.ir.model.occurrences.is_empty());
}

fn rooted_two_part_studio() -> Model {
    let model = two_part_studio(0.0);
    let mut wire = json::to_value(&model.ir).unwrap();
    wire["model"]["product_definitions"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id":"synthetic:test:component#whole", "storage":{"kind":"file", "document":{}},
            "bodies":[], "bom_properties":{},
            "occurrences":["synthetic:test:occurrence#0", "synthetic:test:occurrence#1"],
            "instance_bodies":[]
        }));
    Model {
        ir: cadmpeg_ir::CadIr::from_json(&wire.to_string()).unwrap(),
        ..model
    }
}

#[test]
fn part_studio_flattening_flattens_a_rooted_studio_in_the_unmodified_state() {
    let mut model = rooted_two_part_studio();
    part_studio_bodies(&mut model);
    assert!(model.ir.model.occurrences.is_empty());
    assert!(model.ir.model.product_definitions[2].occurrences.is_empty());
}

#[test]
fn part_studio_flattening_keeps_insertion_state_and_nested_ownership() {
    for state in [
        "override",
        "suppressed",
        "unstated-placement",
        "hidden",
        "nested",
        "shared",
        "external",
    ] {
        let mut model = rooted_two_part_studio();
        let child = model.ir.model.occurrences[0].id.clone();
        match state {
            "override" => {
                model.ir.model.occurrences[0].overrides = json::from_value(json!([
                    {"path":[{"occurrence":{"kind":"occurrence","value":child}}], "visible":false}
                ]))
                .unwrap();
            }
            "suppressed" => model.ir.model.occurrences[0].suppressed = Some(true),
            "unstated-placement" => model.ir.model.occurrences[0].transform = None,
            "hidden" => model.ir.model.occurrences[0].visible = Some(false),
            "nested" => {
                model.ir.model.product_definitions[2].occurrences.remove(0);
                model.ir.model.product_definitions[1]
                    .occurrences
                    .push(child);
            }
            "shared" => {
                model.ir.model.occurrences[1].prototype =
                    model.ir.model.occurrences[0].prototype.clone();
            }
            "external" => {
                let child = model.ir.model.occurrences[0].prototype.as_str().to_owned();
                let definition = model
                    .ir
                    .model
                    .product_definitions
                    .iter_mut()
                    .find(|d| d.id.as_str() == child)
                    .unwrap();
                definition.storage = cadmpeg_ir::products::Storage::External(
                    cadmpeg_ir::ExternalDocument::default(),
                );
            }
            _ => panic!("unknown synthetic insertion state"),
        }
        let before = model.ir.clone();
        part_studio_bodies(&mut model);
        assert_eq!(model.ir, before, "{state}");
    }
}

#[test]
fn omitted_feature_has_no_placement_or_suppression_annotation() {
    let mut model = crate::test_support::read_bytes(
        std::path::Path::new("synthetic.onshape-bundle"),
        &fixture("default-plane-regions"),
        &mut Report::default(),
    )
    .unwrap();
    model.source_fidelity.annotations = cadmpeg_ir::annotations::Annotations::default();
    let source = json!({"featureId":"drawn-profile","featureType":"newSketch"});
    super::annotate(
        &mut model,
        &[source],
        &super::history::History::default(),
        &std::collections::BTreeSet::new(),
    )
    .unwrap();
    for key in [
        id("sketch", "drawn-profile"),
        id("feature", "drawn-profile"),
    ] {
        assert!(!model
            .source_fidelity
            .annotations
            .exactness()
            .contains_key(key.as_str()));
    }
}

#[test]
fn rollback_ids_bind_multiple_parts_after_names_change() {
    let mut report = Report::default();
    let mut model = crate::test_support::read_bytes(
        std::path::Path::new("synthetic.onshape-bundle"),
        &fixture("revolve"),
        &mut report,
    )
    .unwrap();
    let mut second = model.ir.geometry.bodies[0].clone();
    second.id = cadmpeg_ir::ids::BodyId::mint(id("body", "second")).unwrap();
    second.name = Some("Final second".into());
    model.ir.geometry.bodies[0].name = Some("Final first".into());
    model.ir.geometry.bodies.push(second);
    let bytes = with_parts(&[
        (0, &[]),
        (1, &[("first", "Initial"), ("second", "Initial")]),
        (2, &[("first", "Final first"), ("second", "Final second")]),
    ]);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, view) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let bundle = archive::Bundle::open(&ctx, view).unwrap();
    let inputs = topology::Inputs::new(
        &bundle,
        "partstudios/studio",
        "synthetic-microversion",
        &[],
        &mut super::Report::default(),
    );
    assert!(inputs.parts(0).unwrap().is_empty());
    assert_eq!(inputs.parts(1).unwrap().len(), 2);
    assert_eq!(inputs.parts(2).unwrap().len(), 2);
    let bound = part_bodies(&[0], &inputs, &model, 2);
    assert_eq!(
        bound[&0],
        model
            .ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_body_whose_composite_state_is_not_readable_gives_up_its_snapshot() {
    for (stated, parts) in [
        (json!(false), Some(1)),
        (json!(true), Some(0)),
        (Value::Null, None),
        (json!("false"), None),
    ] {
        let bytes = crate::test_support::review::edit(
            &with_parts(&[(1, &[("first", "Part")])]),
            |path, value| {
                if path.ends_with("bodydetails/1.json") {
                    value["bodies"][0]["consumedByComposite"] = stated.clone();
                }
            },
        );
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, view) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &bytes,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .unwrap();
        let bundle = archive::Bundle::open(&ctx, view).unwrap();
        let inputs = topology::Inputs::new(
            &bundle,
            "partstudios/studio",
            "synthetic-microversion",
            &[],
            &mut super::Report::default(),
        );
        assert_eq!(
            inputs.parts(1).ok().map(|parts| parts.len()),
            parts,
            "{stated}"
        );
        assert_eq!(inputs.solid_parts(1).is_ok(), parts == Some(1), "{stated}");
    }
}

#[test]
fn thin_extrude_replay_refuses_missing_reversal_key() {
    use super::sketch::{SketchFrame, SolvedEntity, SolvedGeometry, SolvedSketch};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;

    let bytes = with_parts(&[]);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, view) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let bundle = archive::Bundle::open(&ctx, view).unwrap();
    let mut report = super::Report::default();
    let inputs = topology::Inputs::new(
        &bundle,
        "partstudios/studio",
        "synthetic-microversion",
        &[],
        &mut report,
    );
    inputs.sketches.borrow_mut().push(SolvedSketch {
        id: SketchId::mint(id("sketch", "sk")).unwrap(),
        owner: id("feature", "sk"),
        name: None,
        frame: SketchFrame {
            origin: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            u_axis: [1.0, 0.0, 0.0],
        },
        entities: vec![SolvedEntity {
            id: SketchEntityId::mint(id("entity", "sk/edge")).unwrap(),
            construction: false,
            endpoint_refs: Vec::new(),
            conic: None,
            geometry: SolvedGeometry::Line {
                start: Point2 { u: 0.0, v: 0.0 },
                end: Point2 { u: 1.0, v: 0.0 },
            },
        }],
        carriers: Vec::new(),
        relations: Vec::new(),
        unread: false,
    });
    let compact = "%B5$QueryM5Sa$entityTypeBa$EntityTypeS4$EDGESb$historyTypeS8$CREATIONSb$operationIdB2$IdA1S9$sk.wireOpS9$queryTypeB9$QueryTypeSd$SKETCH_ENTITYSe$sketchEntityIdS4$edge";
    let wall_query = json!({
        "queryString": format!(
            "query=qCompressed(1.0,{},id);",
            json::to_string(&compact).unwrap()
        )
    });
    let feature = json!({
        "featureId": "thin",
        "featureType": "extrude",
        "name": "Thin",
        "parameters": [
            {"parameterId": "bodyType", "value": "THIN"},
            {"parameterId": "operationType", "value": "NEW"},
            {"parameterId": "endBound", "value": "BLIND"},
            {"parameterId": "depth", "expression": "2 mm"},
            {"parameterId": "wallShape", "queries": [wall_query]}
        ]
    });
    let mut map_report = super::Report::default();
    let mut staged = super::history::Staged::default();
    let usage = super::parameter_usage::ParameterUsage::new(&feature);
    let result = super::features::map(
        &feature,
        1,
        &inputs,
        &super::history::History::default(),
        &mut staged,
        &mut map_report,
        &usage,
    );
    let err = result.expect_err("thin extrude missing oppositeDirection must refuse in replay");
    assert!(
        err.reason.contains("oppositeDirection"),
        "unexpected refusal: {err:?}"
    );
}
