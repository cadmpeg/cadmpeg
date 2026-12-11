// SPDX-License-Identifier: Apache-2.0

use super::*;

pub(super) fn scenario_b_ir() -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::regions::Arrangement;
    use cadmpeg_ir::design::selection::{
        BoundaryUse, Members, PickTarget, Picked, Picks, SketchRegion,
    };

    let source = json!({"format":"solidcraft/87", "name":"Half disk", "units":"mm",
        "params":[{"name":"r","expr":"10 mm","unit":"mm","model":false}],
        "features":[
            {"id":1,"name":"Sketch","type":"sketch","plane":{"type":"origin","name":"XY"},
             "sketch":{"points":[{"id":"origin","pos":[0.0,0.0],"fixed":true},
                {"id":"center","pos":[0.0,0.0],"fixed":true},
                {"id":"bottom","pos":[0.0,-15.0],"fixed":true},
                {"id":"top","pos":[0.0,15.0],"fixed":true}],
                "curves":[{"id":"circle","type":"circle","c":1,"r":10.0},
                    {"id":"line","type":"line","a":2,"b":3}],
                "constraints":[{"id":"k1","type":"radius","c":0,"value":10.0,"param":"r"}]}},
            {"id":2,"name":"Extrude","type":"extrude","sketch":1,"profiles":{"type":"all"},
             "extent":{"distance":"5 mm","direction":"positive"},"operation":"new_body"}]});
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(&source).unwrap()),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap(),
    );
    let mut ir = decoded.ir().clone();
    ir.source = None;
    let sketch = ir.design.sketches[0].id.clone();
    let line = ir
        .design
        .sketch_entities
        .iter()
        .find(|e| {
            matches!(
                &e.definition,
                cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(
                    cadmpeg_ir::design::ops::sketch::PlanarCurve::Line { .. }
                )
            )
        })
        .unwrap()
        .id
        .clone();
    let arrangement = Arrangement::new(&ir.design.sketch_entities, &sketch).unwrap();
    let face = arrangement
        .faces()
        .unwrap()
        .faces()
        .iter()
        .find(|face| {
            face.outer
                .iter()
                .any(|edge| edge.entity == line && edge.reversed)
        })
        .unwrap();
    let region = SketchRegion {
        outer: face
            .outer
            .iter()
            .map(|edge| BoundaryUse {
                entity: edge.entity.clone(),
                fragment: edge.fragment,
            })
            .collect(),
        holes: Vec::new(),
    };
    let FeatureOperation::Extrude(extrude) = &mut ir.design.features[1].definition.operation else {
        panic!()
    };
    extrude.profile.picks = Picks::Named(
        Members::new(vec![Picked {
            target: PickTarget::SketchRegion { sketch, region },
            context: None,
            native: None,
            domain: None,
            witness: None,
            resolved: None,
        }])
        .unwrap(),
    );
    ir
}

#[test]
fn divided_circle_selects_the_right_region() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    let ir = scenario_b_ir();
    let plan = SolidcraftCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut output = Vec::new();
    plan.write_to(&mut output).unwrap();
    let result: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(&output).unwrap();
    assert_eq!(
        result["features"][1]["profiles"],
        json!({"type":"sided_curves",
        "loops":[[{"curve":"c1","side":"inside"},{"curve":"c2","side":"right"}]]})
    );
}

#[test]
fn divided_circle_selects_both_regions() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::regions::Arrangement;
    use cadmpeg_ir::design::selection::{
        BoundaryUse, Members, PickTarget, Picked, Picks, SketchRegion,
    };

    let mut ir = scenario_b_ir();
    let sketch = ir.design.sketches[0].id.clone();
    let arrangement = Arrangement::new(&ir.design.sketch_entities, &sketch).unwrap();
    let picks = arrangement
        .faces()
        .unwrap()
        .faces()
        .iter()
        .map(|face| Picked {
            target: PickTarget::SketchRegion {
                sketch: sketch.clone(),
                region: SketchRegion {
                    outer: face
                        .outer
                        .iter()
                        .map(|edge| BoundaryUse {
                            entity: edge.entity.clone(),
                            fragment: edge.fragment,
                        })
                        .collect(),
                    holes: Vec::new(),
                },
            },
            context: None,
            native: None,
            domain: None,
            witness: None,
            resolved: None,
        })
        .collect();
    let FeatureOperation::Extrude(extrude) = &mut ir.design.features[1].definition.operation else {
        panic!()
    };
    extrude.profile.picks = Picks::Named(Members::new(picks).unwrap());
    let plan = SolidcraftCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut output = Vec::new();
    plan.write_to(&mut output).unwrap();
    let result: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(&output).unwrap();
    let loops = result["features"][1]["profiles"]["loops"]
        .as_array()
        .unwrap();
    assert_eq!(loops.len(), 2);
    assert!(loops.contains(&json!([{"curve":"c1","side":"inside"},{"curve":"c2","side":"left"}])));
    assert!(loops.contains(&json!([{"curve":"c1","side":"inside"},{"curve":"c2","side":"right"}])));
}

#[test]
fn selected_circle_curve_takes_both_faces() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::selection::{Members, PickTarget, Picked, Picks};
    let mut ir = scenario_b_ir();
    let circle = ir
        .design
        .sketch_entities
        .iter()
        .find(|e| {
            matches!(
                &e.definition,
                cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(
                    cadmpeg_ir::design::ops::sketch::PlanarCurve::Circle { .. }
                )
            )
        })
        .unwrap()
        .id
        .clone();
    let FeatureOperation::Extrude(extrude) = &mut ir.design.features[1].definition.operation else {
        panic!()
    };
    extrude.profile.picks = Picks::Named(
        Members::new(vec![Picked {
            target: PickTarget::SketchEntity(circle),
            context: None,
            native: None,
            domain: None,
            witness: None,
            resolved: None,
        }])
        .unwrap(),
    );
    let plan = SolidcraftCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut output = Vec::new();
    plan.write_to(&mut output).unwrap();
    let result: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(&output).unwrap();
    assert_eq!(
        result["features"][1]["profiles"]["loops"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn generated_planar_sketch_and_whole_profile_extrude_read_back() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};

    let source = json!({
        "format": "solidcraft/87", "name": "Plate", "units": "mm", "params": [],
        "features": [
            {"id": 1, "name": "Sketch", "type": "sketch",
             "plane": {"type": "origin", "name": "XZ"},
             "sketch": {"points": [{"id":"p1", "pos":[0.0, 0.0]}, {"id":"p2", "pos":[4.0, 0.0]}, {"id":"p3", "pos":[4.0, 3.0]}, {"id":"p4", "pos":[0.0, 3.0]}],
                        "curves": [{"id":"l1", "type":"line", "a":0, "b":1}, {"id":"l2", "type":"line", "a":1, "b":2}, {"id":"l3", "type":"line", "a":2, "b":3}, {"id":"l4", "type":"line", "a":3, "b":0}], "constraints": []}},
            {"id": 2, "name": "Extrude", "type": "extrude", "sketch": 1, "profiles": {"type":"all"}, "extent": {"distance":"5 mm", "direction":"positive"}, "operation":"new_body"}
        ]
    });
    let bytes = serde_json::to_vec(&source).unwrap();
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(
                &mut Cursor::new(bytes),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap(),
    );
    let plan = SolidcraftCodec
        .plan(
            EncodeInput::new(decoded.ir(), None)
                .with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let generated: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    assert_eq!(
        generated["features"][0]["plane"]["plane"]["y_dir"],
        json!([0.0, 0.0, -1.0])
    );
    assert_eq!(
        generated["features"][0]["sketch"]["curves"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(generated["features"][1]["profiles"]["type"], "all");
    assert!(SolidcraftCodec
        .decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            }
        )
        .is_ok());
}

#[test]
fn generated_two_sided_extrude_keeps_both_distances_and_offset() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};

    let source = json!({
        "format": "solidcraft/87", "name": "Plate", "units": "mm", "params": [],
        "features": [
            {"id": 1, "name": "Sketch", "type": "sketch",
             "plane": {"type": "origin", "name": "XY"},
             "sketch": {"points": [{"id":"p1", "pos":[0.0, 0.0]}, {"id":"p2", "pos":[4.0, 0.0]}, {"id":"p3", "pos":[0.0, 3.0]}],
                        "curves": [{"id":"l1", "type":"line", "a":0, "b":1}, {"id":"l2", "type":"line", "a":1, "b":2}, {"id":"l3", "type":"line", "a":2, "b":0}], "constraints": []}},
            {"id": 2, "name": "Extrude", "type": "extrude", "sketch": 1, "profiles": {"type":"all"}, "extent": {"distance":"5 mm", "distance2":"2 mm", "start_offset":"3 mm", "direction":"positive"}, "operation":"new_body"}
        ]
    });
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(&source).unwrap()),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap(),
    );
    let plan = SolidcraftCodec
        .plan(
            EncodeInput::new(decoded.ir(), None)
                .with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let generated: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    assert_eq!(generated["features"][1]["extent"]["distance"], "5 mm");
    assert_eq!(generated["features"][1]["extent"]["distance2"], "2 mm");
    assert_eq!(generated["features"][1]["extent"]["start_offset"], "3 mm");
}

pub(super) fn scenario_a_ir() -> cadmpeg_ir::document::CadIr {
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
            {"id":2,"name":"Extrude","type":"extrude","sketch":1,"profiles":{"type":"all"},
             "extent":{"distance":"d","direction":"positive"},"operation":"new_body"}
        ]
    });
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(&source).unwrap()),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap(),
    );
    let mut ir = decoded.ir().clone();
    ir.source = None;
    let depth = ir
        .design
        .parameters
        .iter()
        .find(|p| p.name.as_ref().is_some_and(|name| name.as_str() == "d"))
        .unwrap()
        .id
        .clone();
    let cadmpeg_ir::design::feature::FeatureOperation::Extrude(extrude) =
        &mut ir.design.features[1].definition.operation
    else {
        panic!("expected extrude")
    };
    let Some(cadmpeg_ir::design::ops::shared::Span::Between { end, .. }) = &mut extrude.span else {
        panic!("expected blind span")
    };
    **end = cadmpeg_ir::design::ops::shared::Limit::Amount(
        cadmpeg_ir::design::dimension::Dimension::Parameter(depth),
    );
    ir
}

#[test]
fn constrained_rectangle_retains_live_dimensions() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    let ir = scenario_a_ir();
    let plan = SolidcraftCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut output = Vec::new();
    plan.write_to(&mut output).unwrap();
    let result: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(&output).unwrap();
    let constraints = result["features"][0]["sketch"]["constraints"]
        .as_array()
        .unwrap();
    assert!(constraints
        .iter()
        .any(|c| c["type"] == "distance_x" && c["param"] == "w"));
    assert!(constraints
        .iter()
        .any(|c| c["type"] == "distance_y" && c["param"] == "h"));
    assert_eq!(result["features"][1]["extent"]["distance"], "d");
}

#[test]
fn inactive_unsupported_constraint_is_skipped_and_active_is_refused() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    use cadmpeg_ir::design::{dimension::Dimension, ops::sketch::SketchRelation};
    let mut ir = scenario_a_ir();
    ir.design.sketch_constraints[0].relation = SketchRelation::Native {
        kind: cadmpeg_core::text::NonBlankString::new("unsupported").unwrap(),
        operands: Vec::new(),
        values: Vec::new(),
    };
    let encode = |ir: &cadmpeg_ir::document::CadIr| {
        let plan = SolidcraftCodec.plan(
            EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )?;
        plan.write_to(&mut Vec::new())
    };
    assert!(matches!(
        encode(&ir),
        Err(cadmpeg_ir::codec::write::EncodeError::Failed(_))
    ));
    ir.design.sketch_constraints[0].active = Some(Dimension::Literal(false));
    assert!(encode(&ir).is_ok());
}

pub(super) fn scenario_c1_ir() -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    use cadmpeg_ir::design::construction::{ConstructionInput, InputReference};
    use cadmpeg_ir::design::names::{GenerationRole, NameKind, TopoName};
    use cadmpeg_ir::design::ops::sketch::SketchPlane;
    use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
    let base = scenario_a_ir();
    let plan = SolidcraftCodec
        .plan(
            EncodeInput::new(&base, None)
                .with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let mut source: serde_json::Value =
        cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    source["params"].as_array_mut().unwrap().extend([
        json!({"name":"pocket_r","expr":"3 mm","unit":"mm","model":false}),
        json!({"name":"pocket_d","expr":"10 mm","unit":"mm","model":false}),
    ]);
    source["features"].as_array_mut().unwrap().extend([
        json!({"id":3,"name":"Sketch2","type":"sketch","plane":{"type":"custom","plane":{"origin":[0,0,45],"x_dir":[1,0,0],"y_dir":[0,1,0]}},"sketch":{"points":[{"id":"origin","pos":[0,0],"fixed":true},{"id":"center","pos":[5,5],"fixed":true}],"curves":[{"id":"circle","type":"circle","c":1,"r":3}],"constraints":[{"id":"radius","type":"radius","c":0,"value":3,"param":"pocket_r"}]} }),
        json!({"id":4,"name":"Extrude2","type":"extrude","sketch":3,"profiles":{"type":"all"},"extent":{"distance":"pocket_d","direction":"negative"},"operation":"cut"})
    ]);
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(&source).unwrap()),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap(),
    );
    let mut ir = decoded.ir().clone();
    ir.source = None;
    let depth = ir
        .design
        .parameters
        .iter()
        .find(|p| p.name.as_ref().is_some_and(|n| n.as_str() == "d"))
        .unwrap()
        .id
        .clone();
    let cadmpeg_ir::design::feature::FeatureOperation::Extrude(extrude) =
        &mut ir.design.features[1].definition.operation
    else {
        panic!()
    };
    let Some(cadmpeg_ir::design::ops::shared::Span::Between { end, .. }) = &mut extrude.span else {
        panic!()
    };
    **end = cadmpeg_ir::design::ops::shared::Limit::Amount(
        cadmpeg_ir::design::dimension::Dimension::Parameter(depth),
    );
    let feature = ir.design.features[1].id.clone();
    let SketchPlane::Placed(plane) = &mut ir.design.sketches[1].plane else {
        panic!()
    };
    plane.inputs.push(ConstructionInput {
        role: None,
        reference: Some(InputReference::Picks(Selection {
            at: Anchor::Input,
            picks: Picks::Named(
                Members::new(vec![Picked {
                    target: PickTarget::Entity(TopoName::Generated {
                        kind: NameKind::Face,
                        feature,
                        role: Some(GenerationRole::End),
                        generator: None,
                        index: None,
                    }),
                    context: None,
                    native: None,
                    domain: None,
                    witness: None,
                    resolved: None,
                }])
                .unwrap(),
            ),
            native: None,
        })),
        value: None,
        reversed: None,
    });
    ir
}

#[test]
fn face_attached_sketch_uses_live_lineage() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    let ir = scenario_c1_ir();
    let plan = SolidcraftCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut output = Vec::new();
    plan.write_to(&mut output).unwrap();
    let result: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(&output).unwrap();
    let plane = &result["features"][2]["plane"];
    assert_eq!(plane["type"], "face");
    assert_eq!(plane["name"], "F2:top");
    assert_eq!(
        plane["anchor"]["target"]["certificate"],
        json!({"kind":"lineage"})
    );
    assert_eq!(plane["anchor"]["target"]["body"], "Body1");
    assert_eq!(plane["anchor"]["target"]["origin_feature"], 2);
}
