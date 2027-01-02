// SPDX-License-Identifier: Apache-2.0

use super::*;

fn generated_bytes(ir: &CadIr) -> Vec<u8> {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    bytes
}

pub(super) fn generate(ir: &CadIr) -> serde_json::Value {
    cadmpeg_core::serde_erase::json::from_slice(&generated_bytes(ir)).unwrap()
}

pub(crate) fn body_operation_ir(operation: &serde_json::Value) -> CadIr {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::body::PatternSeeds;
    use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
    let source = json!({"format":"solidcraft/87", "name":"Operations", "units":"mm",
        "params":[{"name":"n","expr":"2","model":false}],
        "features":[{"id":1,"name":"Box","type":"box","corner":[0,0,0],"length":"10 mm","width":"10 mm","height":"5 mm","operation":"new_body"}, operation]});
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
    let selection = Selection::new(
        Anchor::Input,
        Picks::Named(
            Members::new(vec![Picked::new(PickTarget::FeatureResult(
                ir.design.features[0].id.clone(),
            ))])
            .unwrap(),
        ),
    );
    match &mut ir.design.features[1].definition.operation {
        FeatureOperation::Pattern(pattern) => {
            let PatternSeeds::Bodies { bodies, .. } = &mut pattern.seeds else {
                panic!()
            };
            *bodies = selection;
        }
        FeatureOperation::TransformBodies(transform) => transform.bodies = selection,
        _ => panic!("operation was not decoded"),
    }
    ir
}

pub(super) fn rectangular_pattern_ir() -> CadIr {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::shared::{PatternLayout, Spacing};
    let mut ir = body_operation_ir(
        &json!({"id":2,"name":"Pattern","type":"pattern","features":[],"bodies":["Body1"],"pattern":{"type":"rectangular","dir1":[1,0,0],"count1":"2","spacing1":"20 mm"}}),
    );
    let FeatureOperation::Pattern(pattern) = &mut ir.design.features[1].definition.operation else {
        panic!()
    };
    let PatternLayout::Linear(layout) = &mut pattern.layout else {
        panic!()
    };
    let Spacing::Pitch { count, .. } = &mut layout.first.run.spacing else {
        panic!()
    };
    *count = Some(Dimension::Parameter(ir.design.parameters[0].id.clone()));
    ir
}

#[test]
fn generated_body_operations() {
    let cases = [
        (
            rectangular_pattern_ir(),
            json!({"type":"rectangular","dir1":[1.0,0.0,0.0],"count1":"n","spacing1":"20 mm"}),
        ),
        (
            body_operation_ir(
                &json!({"id":2,"name":"Pattern","type":"pattern","features":[],"bodies":["Body1"],"pattern":{"type":"circular","origin":[0,0,0],"axis":[0,0,1],"count":"4","angle":"360 deg"}}),
            ),
            json!("circular"),
        ),
        (
            body_operation_ir(
                &json!({"id":2,"name":"Mirror","type":"mirror","features":[],"bodies":["Body1"],"plane":{"type":"origin","name":"YZ"}}),
            ),
            json!("mirror"),
        ),
        (
            body_operation_ir(
                &json!({"id":2,"name":"Scale","type":"scale","bodies":["Body1"],"origin":[0,0,0],"factor":"2"}),
            ),
            json!("scale"),
        ),
    ];
    for (index, (ir, expected)) in cases.into_iter().enumerate() {
        let document = generate(&ir);
        let feature = &document["features"][1];
        if index == 0 {
            assert_eq!(feature["pattern"], expected);
        } else if index == 1 {
            assert_eq!(feature["pattern"]["type"], expected);
            assert_eq!(feature["pattern"]["angle"], "360 deg");
            assert_eq!(feature["pattern"]["count"], "4");
        } else {
            assert_eq!(feature["type"], expected);
            if index == 2 {
                assert_eq!(feature["plane"], json!({"type": "origin", "name": "YZ"}));
            } else {
                assert_eq!(feature["factor"], "2");
                assert_eq!(feature["origin"], json!([0.0, 0.0, 0.0]));
            }
        }
        assert_eq!(feature["bodies"], json!(["Body1"]));
    }
}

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
                fragment: edge.fragment,
                ..BoundaryUse::whole(edge.entity.clone())
            })
            .collect(),
        ..SketchRegion::new()
    };
    let FeatureOperation::Extrude(extrude) = &mut ir.design.features[1].definition.operation else {
        panic!()
    };
    extrude.loops = None;
    extrude.profile.picks = Picks::Named(
        Members::new(vec![Picked::new(PickTarget::SketchRegion {
            sketch,
            region,
        })])
        .unwrap(),
    );
    ir
}

#[test]
fn divided_circle_selects_both_regions() {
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
        .map(|face| {
            Picked::new(PickTarget::SketchRegion {
                sketch: sketch.clone(),
                region: SketchRegion {
                    outer: face
                        .outer
                        .iter()
                        .map(|edge| BoundaryUse {
                            fragment: edge.fragment,
                            ..BoundaryUse::whole(edge.entity.clone())
                        })
                        .collect(),
                    ..SketchRegion::new()
                },
            })
        })
        .collect();
    let FeatureOperation::Extrude(extrude) = &mut ir.design.features[1].definition.operation else {
        panic!()
    };
    extrude.profile.picks = Picks::Named(Members::new(picks).unwrap());
    let result = generate(&ir);
    let loops = result["features"][1]["profiles"]["loops"]
        .as_array()
        .unwrap();
    assert_eq!(loops.len(), 2);
    assert!(
        loops.contains(&json!([{"curve":"circle","side":"inside"},{"curve":"line","side":"left"}]))
    );
    assert!(loops
        .contains(&json!([{"curve":"circle","side":"inside"},{"curve":"line","side":"right"}])));
}

#[test]
fn selected_circle_curve_takes_both_faces() {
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
    extrude.profile.picks =
        Picks::Named(Members::new(vec![Picked::new(PickTarget::SketchEntity(circle))]).unwrap());
    let result = generate(&ir);
    assert_eq!(
        result["features"][1]["profiles"]["loops"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn generated_two_sided_extrude_keeps_both_distances_and_offset() {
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
    let generated = generate(&crate::test_support::design_ir(&source));
    assert_eq!(generated["features"][1]["extent"]["distance"], "5 mm");
    assert_eq!(generated["features"][1]["extent"]["distance2"], "2 mm");
    assert_eq!(generated["features"][1]["extent"]["start_offset"], "3 mm");
}

fn plate() -> CadIr {
    let source = json!({
        "format": "solidcraft/87", "name": "Plate", "units": "mm", "params": [],
        "features": [
            {"id": 1, "name": "Sketch", "type": "sketch",
             "plane": {"type": "origin", "name": "XY"},
             "sketch": {"points": [{"id":"p1", "pos":[0.0, 0.0]}, {"id":"p2", "pos":[4.0, 0.0]}, {"id":"p3", "pos":[0.0, 3.0]}],
                        "curves": [{"id":"l1", "type":"line", "a":0, "b":1}, {"id":"l2", "type":"line", "a":1, "b":2}, {"id":"l3", "type":"line", "a":2, "b":0}], "constraints": []}},
            {"id": 2, "name": "Extrude", "type": "extrude", "sketch": 1, "profiles": {"type":"all"}, "extent": {"distance":"5 mm", "direction":"positive"}, "operation":"new_body"}
        ]
    });
    let mut ir = crate::test_support::design_ir(&source);
    ir.source = None;
    ir
}

fn plate_extrude(ir: &mut CadIr) -> &mut cadmpeg_ir::design::ops::swept::Extrude {
    let cadmpeg_ir::design::feature::FeatureOperation::Extrude(extrude) =
        &mut ir.design.features[1].definition.operation
    else {
        panic!("expected extrude")
    };
    extrude
}

#[test]
fn a_blind_extrude_is_a_positive_distance_on_its_side() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::scalar::Length;

    let span = |amount: f64, against: bool| {
        let amount = Box::new(Limit::Amount(Dimension::Literal(
            Length::new(amount).unwrap(),
        )));
        let (start, end) = if against {
            (amount, Box::new(Limit::AtOrigin))
        } else {
            (Box::new(Limit::AtOrigin), amount)
        };
        Some(Span::Between { start, end })
    };
    for (amount, against, direction) in [
        (5.0, false, "positive"),
        (5.0, true, "negative"),
        (-5.0, false, "negative"),
        (-5.0, true, "positive"),
    ] {
        let mut ir = plate();
        let extrude = plate_extrude(&mut ir);
        extrude.span = span(amount, against);
        extrude.outside = Some(Dimension::Literal(false));
        let extent = &generate(&ir)["features"][1]["extent"];
        assert_eq!(extent["distance"], "5 mm", "{amount} {against}");
        assert_eq!(extent["direction"], direction, "{amount} {against}");
    }
}

#[test]
fn a_fixed_direction_along_the_sketch_normal_is_a_side_of_the_sketch() {
    use cadmpeg_ir::design::construction::Construction;
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    use cadmpeg_ir::scalar::UnitVector3;

    let along = |direction| {
        let mut ir = plate();
        plate_extrude(&mut ir).direction = Some(ExtrudeDirection::Along {
            direction: Box::new(Construction::new(Vec::new(), Some(direction))),
            lengths_along_normal: None,
        });
        ir
    };
    for (direction, side) in [
        (UnitVector3::Z_AXIS, "positive"),
        (UnitVector3::Z_AXIS.negated(), "negative"),
    ] {
        let ir = along(direction);
        assert_eq!(generate(&ir)["features"][1]["extent"]["direction"], side);
    }
}

#[test]
fn an_extrude_reports_the_source_options_and_the_result_form_it_does_not_store() {
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::options::NativeOption;

    let mut ir = plate();
    let id = ir.design.features[1].id.clone();
    let extrude = plate_extrude(&mut ir);
    extrude.output.body = None;
    extrude.native_options.insert(
        cadmpeg_ir::codec_name!("sldprt:draft_angle"),
        NativeOption::Angle(Dimension::Literal(
            cadmpeg_ir::scalar::Angle::new(0.1).unwrap(),
        )),
    );
    let report = crate::test_support::encoder()
        .plan(EncodeInput::new(&ir, None))
        .unwrap()
        .report()
        .clone();
    for (code, named) in [
        ("value.unwritable", format!("{id} sldprt:draft_angle")),
        ("feature.lowered", id.to_string()),
    ] {
        assert!(
            report
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == code && loss.message.contains(&named)),
            "{code}: {:#?}",
            report.losses
        );
    }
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
        let plan = crate::test_support::encoder().plan(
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

#[test]
fn a_design_keeps_the_ids_of_its_features_and_of_its_sketch_parts() {
    let doc = json!({
        "format": "solidcraft/87",
        "name": "Ids",
        "units": "mm",
        "params": [],
        "features": [{
            "id": 7,
            "name": "Sketch1",
            "suppressed": false,
            "type": "sketch",
            "plane": {"type": "origin", "name": "XY"},
            "sketch": {
                "points": [
                    {"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                    {"id": "p4", "pos": [1.0, 2.0]},
                    {"id": "p9", "pos": [11.0, 2.0]},
                    {"id": "p2", "pos": [11.0, 9.0]}
                ],
                "curves": [
                    {"id": "l5", "type": "line", "a": 1, "b": 2},
                    {"id": "l3", "type": "line", "a": 2, "b": 3}
                ],
                "constraints": [
                    {"id": "k6", "type": "horizontal", "l": 0},
                    {"id": "k2", "type": "vertical", "l": 1}
                ]
            }
        }, {
            "id": 12, "name": "Box", "type": "box", "corner": [0, 0, 0],
            "length": "10 mm", "width": "10 mm", "height": "5 mm", "operation": "new_body"
        }]
    });
    let written = generate(&crate::test_support::design_ir(&doc));
    assert_eq!(written["features"][0]["id"], 7);
    assert_eq!(written["features"][1]["id"], 12);
    // The order of the parts is not the order of the source, so each part
    // is found by its id.
    let sketch = &written["features"][0]["sketch"];
    let found = |field: &str, id: &str| -> (usize, serde_json::Value) {
        let mut items = sketch[field].as_array().unwrap().iter().enumerate();
        let (place, item) = items.find(|(_, item)| item["id"] == id).expect(id);
        (place, item.clone())
    };
    let (origin, p4, p9, p2) = (
        found("points", "origin"),
        found("points", "p4"),
        found("points", "p9"),
        found("points", "p2"),
    );
    assert_eq!(origin.1["pos"], json!([0.0, 0.0]));
    assert_eq!(p4.1["pos"], json!([1.0, 2.0]));
    assert_eq!(p9.1["pos"], json!([11.0, 2.0]));
    assert_eq!(p2.1["pos"], json!([11.0, 9.0]));
    assert_eq!(sketch["points"].as_array().unwrap().len(), 4);
    let (l5, l3) = (found("curves", "l5"), found("curves", "l3"));
    assert_eq!((&l5.1["a"], &l5.1["b"]), (&json!(p4.0), &json!(p9.0)));
    assert_eq!((&l3.1["a"], &l3.1["b"]), (&json!(p9.0), &json!(p2.0)));
    let (k6, k2) = (found("constraints", "k6"), found("constraints", "k2"));
    assert_eq!(
        (&k6.1["type"], &k6.1["l"]),
        (&json!("horizontal"), &json!(l5.0))
    );
    assert_eq!(
        (&k2.1["type"], &k2.1["l"]),
        (&json!("vertical"), &json!(l3.0))
    );
}

#[test]
fn a_feature_of_another_format_gets_an_id_that_no_feature_has() {
    let doc = json!({
        "format": "solidcraft/87", "name": "Ids", "units": "mm", "params": [],
        "features": [
            {"id": 2, "name": "A", "type": "box", "corner": [0, 0, 0],
             "length": "10 mm", "width": "10 mm", "height": "5 mm", "operation": "new_body"},
            {"id": 1, "name": "B", "type": "box", "corner": [20, 0, 0],
             "length": "10 mm", "width": "10 mm", "height": "5 mm", "operation": "new_body"}
        ]
    });
    let mut ir = crate::test_support::design_ir(&doc);
    assert_eq!(ir.design.features[1].name.as_deref(), Some("A"));
    let old = ir.design.features[1].id.clone();
    let new: cadmpeg_ir::design::ids::FeatureId = "usd:design:feature#/A".try_into().unwrap();
    let text = cadmpeg_core::serde_erase::json::to_string(&ir).unwrap();
    let text = text.replace(old.as_str(), new.as_str());
    ir = cadmpeg_core::serde_erase::json::from_slice(text.as_bytes()).unwrap();
    let written = generate(&ir);
    assert_eq!(written["features"][0]["name"], "A");
    assert_eq!(written["features"][0]["id"], 2);
    assert_eq!(written["features"][1]["id"], 1);
}

#[test]
fn a_design_keeps_its_format_between_87_and_the_current_one() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    let written = |format: u32, target: &'static str| {
        let doc = json!({
            "format": format!("solidcraft/{format}"), "name": "Format", "units": "mm",
            "params": [],
            "features": [{"id": 1, "name": "A", "type": "box", "corner": [0, 0, 0],
                "length": "10 mm", "width": "10 mm", "height": "5 mm", "operation": "new_body"}]
        });
        let ir = crate::test_support::design_ir(&doc);
        let plan = crate::test_support::encoder()
            .plan(EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(target)))
            .unwrap();
        let mut bytes = Vec::new();
        plan.write_to(&mut bytes).unwrap();
        let document: serde_json::Value =
            cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
        document["format"].clone()
    };
    assert_eq!(written(108, "solidcraft:json-v110"), "solidcraft/108");
    assert_eq!(written(110, "solidcraft:json-v110"), "solidcraft/110");
    // A format before 88 has steps that the generator does not apply, and
    // the other target states its own format.
    assert_eq!(written(57, "solidcraft:json-v110"), "solidcraft/110");
    assert_eq!(written(108, "solidcraft:json-v87"), "solidcraft/87");
}

#[test]
fn a_rib_and_a_web_keep_the_records_that_the_design_states() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    let wall = |id: u64, name: &str, more: serde_json::Value| {
        let mut record = json!({
            "id": id, "name": name, "type": "rib", "sketch": 3, "curves": ["r1"],
            "thickness": "2 mm", "copies_keep_side": true, "whole_curves": true,
            "suppressed": false
        });
        for (field, value) in more.as_object().unwrap() {
            record[field] = value.clone();
        }
        record
    };
    let walls = [
        wall(
            4,
            "Rib",
            json!({"symmetric": true, "draft": "3", "name_kept_by": []}),
        ),
        wall(5, "Web", json!({"web": true, "name_kept_by": []})),
        wall(
            6,
            "Apart",
            json!({"new_body": true, "body_names": ["Body2"]}),
        ),
    ];
    let mut features = vec![
        json!({"id": 1, "name": "Floor", "type": "box", "corner": [0, 0, 0],
            "length": "40 mm", "width": "20 mm", "height": "5 mm", "operation": "new_body"}),
        json!({"id": 2, "name": "Wall", "type": "box", "corner": [0, 0, 0],
            "length": "5 mm", "width": "20 mm", "height": "30 mm", "operation": "join"}),
        json!({"id": 3, "name": "RibSketch", "type": "sketch",
            "plane": {"type": "offset", "base": {"type": "origin", "name": "XZ"},
                "distance": "10 mm"},
            "sketch": {"constraints": [], "curves": [
                {"id": "r1", "type": "line", "a": 1, "b": 2, "construction": false}],
                "points": [
                    {"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                    {"id": "r1.start", "pos": [30.0, -5.0], "fixed": false},
                    {"id": "r1.end", "pos": [5.0, -25.0], "fixed": false}]}}),
    ];
    features.extend(walls.iter().cloned());
    let doc = json!({
        "format": "solidcraft/108", "name": "Walls", "units": "mm", "params": [],
        "features": features
    });
    let ir = crate::test_support::design_ir(&doc);
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(&ir, None)
                .with_target(TargetRequest::Explicit("solidcraft:json-v110")),
        )
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let document: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    let written = document["features"].as_array().unwrap();
    assert_eq!(written.len(), 6, "{written:?}");
    assert_eq!(&written[3..], &walls[..]);
}

#[test]
fn native_solidcraft_constraint_round_trips() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    let doc = json!({
        "format": "solidcraft/87",
        "name": "NativeConstraint",
        "units": "mm",
        "params": [],
        "features": [{
            "id": 1,
            "name": "Sketch1",
            "suppressed": false,
            "type": "sketch",
            "plane": {"type": "origin", "name": "XY"},
            "sketch": {
                "points": [
                    {"id": "p1", "pos": [0.0, 0.0]},
                    {"id": "p2", "pos": [10.0, 0.0]},
                    {"id": "p3", "pos": [10.0, 10.0]},
                    {"id": "p4", "pos": [0.0, 10.0]}
                ],
                "curves": [
                    {"id": "c1", "type": "line", "a": 0, "b": 1},
                    {"id": "c2", "type": "line", "a": 1, "b": 2},
                    {"id": "c3", "type": "line", "a": 2, "b": 3},
                    {"id": "c4", "type": "line", "a": 3, "b": 0}
                ],
                "constraints": [
                    {"id": "k1", "type": "arc_length", "c": 0, "value": 10.0}
                ]
            }
        }]
    });
    let ir = crate::test_support::design_ir(&doc);
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .expect("solidcraft native constraint should regenerate without freezing");
    let mut out = Vec::new();
    plan.write_to(&mut out).unwrap();
    let written: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(&out).unwrap();
    assert_eq!(written["features"][0]["type"], "sketch");
    assert_eq!(
        written["features"][0]["sketch"]["constraints"][0]["type"],
        "arc_length"
    );
}

#[test]
fn opaque_solidcraft_constraints_round_trip_with_fields_and_flags() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    let doc = json!({
        "format": "solidcraft/87",
        "name": "OpaqueConstraints",
        "units": "mm",
        "params": [],
        "features": [{
            "id": 1,
            "name": "Sketch1",
            "suppressed": false,
            "type": "sketch",
            "plane": {"type": "origin", "name": "XY"},
            "sketch": {
                "points": [
                    {"id": "p1", "pos": [0.0, 0.0]},
                    {"id": "p2", "pos": [10.0, 0.0]},
                    {"id": "p3", "pos": [0.0, 10.0]},
                    {"id": "p4", "pos": [5.0, 0.0]}
                ],
                "curves": [
                    {"id": "c1", "type": "line", "a": 0, "b": 1, "infinite": true},
                    {"id": "c2", "type": "line", "a": 0, "b": 2, "infinite": true},
                    {"id": "c3", "type": "line", "a": 0, "b": 1}
                ],
                "constraints": [
                    {"id": "k1", "type": "arc_length", "c": 2, "value": 10.0, "driven": true, "text": "arc"},
                    {"id": "k2", "type": "angle", "a": 0, "b": 1, "value": 1.0, "flip": true},
                    {"id": "k3", "type": "equal", "a": 0, "b": 1},
                    {"id": "k4", "type": "length", "l": 0, "value": 10.0},
                    {"id": "k5", "type": "midpoint", "l": 0, "p": 3}
                ]
            }
        }]
    });
    let ir = crate::test_support::design_ir(&doc);
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .expect("opaque solidcraft constraints should round-trip");
    let mut out = Vec::new();
    plan.write_to(&mut out).unwrap();
    let written: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(&out).unwrap();
    let constraints = written["features"][0]["sketch"]["constraints"]
        .as_array()
        .unwrap();
    let arc = constraints
        .iter()
        .find(|c| c["type"] == "arc_length")
        .unwrap();
    assert_eq!(arc["driven"], true);
    assert_eq!(arc["text"], "arc");
    assert!(arc.get("c").is_some());
    let ang = constraints.iter().find(|c| c["type"] == "angle").unwrap();
    assert_eq!(ang["flip"], true);
    assert!(ang.get("a").is_some() && ang.get("b").is_some());
    assert!(constraints
        .iter()
        .any(|c| c["type"] == "equal" && c.get("a").is_some() && c.get("b").is_some()));
    assert!(constraints
        .iter()
        .any(|c| c["type"] == "length" && c.get("l").is_some()));
    assert!(constraints
        .iter()
        .any(|c| c["type"] == "midpoint" && c.get("l").is_some() && c.get("p").is_some()));

    let mut missing_fields = ir.clone();
    missing_fields.design.sketch_constraints[0]
        .native_options
        .remove(&cadmpeg_ir::codec_name!("solidcraft:operand_fields"));
    assert!(
        crate::test_support::encoder()
            .plan(
                EncodeInput::new(&missing_fields, None)
                    .with_target(TargetRequest::Explicit("solidcraft:json-v87")),
            )
            .is_err(),
        "arc_length without operand_fields must be refused instead of guessing c"
    );
}

pub(super) fn scenario_c1_ir() -> cadmpeg_ir::document::CadIr {
    scenario_c_ir_inner(false)
}

pub(super) fn scenario_c_ir() -> cadmpeg_ir::document::CadIr {
    scenario_c_ir_inner(true)
}

fn scenario_c_ir_inner(fillet: bool) -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::design::construction::{ConstructionInput, InputReference};
    use cadmpeg_ir::design::names::{GenerationRole, NameKind, TopoName};
    use cadmpeg_ir::design::ops::sketch::SketchPlane;
    use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
    let base = scenario_a_ir();
    let mut source = generate(&base);
    source["params"].as_array_mut().unwrap().extend([
        json!({"name":"pocket_r","expr":"3 mm","unit":"mm","model":false}),
        json!({"name":"pocket_d","expr":"10 mm","unit":"mm","model":false}),
    ]);
    source["features"].as_array_mut().unwrap().extend([
        json!({"id":3,"name":"Sketch2","type":"sketch","plane":{"type":"custom","plane":{"origin":[0,0,45],"x_dir":[1,0,0],"y_dir":[0,1,0]}},"sketch":{"points":[{"id":"origin","pos":[0,0],"fixed":true},{"id":"center","pos":[5,5],"fixed":true}],"curves":[{"id":"circle","type":"circle","c":1,"r":3}],"constraints":[{"id":"radius","type":"radius","c":0,"value":3,"param":"pocket_r"}]} }),
        json!({"id":4,"name":"Extrude2","type":"extrude","sketch":3,"profiles":{"type":"all"},"extent":{"distance":"pocket_d","direction":"negative"},"operation":"cut"})
    ]);
    if fillet {
        source["params"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":"fillet_r","expr":"1 mm","unit":"mm","model":false}));
        source["features"].as_array_mut().unwrap().push(
            json!({"id":5,"name":"Fillet1","type":"fillet","edges":[[8,5,45]],"radius":"fillet_r"}),
        );
    }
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
        reference: Some(InputReference::Picks(Selection::new(
            Anchor::Input,
            Picks::Named(
                Members::new(vec![Picked::new(PickTarget::Entity(TopoName::Generated {
                    kind: NameKind::Face,
                    feature,
                    role: Some(GenerationRole::End),
                    generator: None,
                    index: None,
                }))])
                .unwrap(),
            ),
        ))),
        ..ConstructionInput::new()
    });
    if fillet {
        use cadmpeg_ir::design::dimension::Dimension;
        use cadmpeg_ir::design::names::Generator;
        use cadmpeg_ir::design::ops::dressup::{FilletSet, FilletSize};
        use cadmpeg_ir::design::selection::Witness;
        let radius = ir
            .design
            .parameters
            .iter()
            .find(|p| p.name.as_ref().is_some_and(|n| n.as_str() == "fillet_r"))
            .unwrap()
            .id
            .clone();
        let circle = ir
            .design
            .sketch_entities
            .iter()
            .find(|e| {
                e.sketch == ir.design.sketches[1].id
                    && matches!(
                        e.definition,
                        cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(
                            cadmpeg_ir::design::ops::sketch::PlanarCurve::Circle { .. }
                        )
                    )
            })
            .unwrap()
            .id
            .clone();
        let end = TopoName::Generated {
            kind: NameKind::Face,
            feature: ir.design.features[1].id.clone(),
            role: Some(GenerationRole::End),
            generator: None,
            index: None,
        };
        let side = TopoName::Generated {
            kind: NameKind::Face,
            feature: ir.design.features[3].id.clone(),
            role: Some(GenerationRole::Side),
            generator: Some(Generator::SketchEntity(circle)),
            index: None,
        };
        let pick = Picked {
            witness: Some(Witness {
                point: Some(
                    cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                        8.0, 5.0, 45.0,
                    ))
                    .unwrap(),
                ),
                ..Witness::default()
            }),
            ..Picked::new(PickTarget::Entity(TopoName::Bounded {
                faces: [end.clone(), side].into_iter().collect(),
                ends: std::collections::BTreeSet::new(),
                index: None,
            }))
        };
        let outer_line = ir
            .design
            .sketch_entities
            .iter()
            .filter(|e| {
                e.sketch == ir.design.sketches[0].id
                    && matches!(
                        e.definition,
                        cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(
                            cadmpeg_ir::design::ops::sketch::PlanarCurve::Line { .. }
                        )
                    )
            })
            .nth(1)
            .unwrap()
            .id
            .clone();
        let outer_side = TopoName::Generated {
            kind: NameKind::Face,
            feature: ir.design.features[1].id.clone(),
            role: Some(GenerationRole::Side),
            generator: Some(Generator::SketchEntity(outer_line)),
            index: None,
        };
        let outer = Picked {
            witness: Some(Witness {
                point: Some(
                    cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                        20.0, 5.0, 45.0,
                    ))
                    .unwrap(),
                ),
                ..Witness::default()
            }),
            ..Picked::new(PickTarget::Entity(TopoName::Bounded {
                faces: [end, outer_side].into_iter().collect(),
                ends: std::collections::BTreeSet::new(),
                index: None,
            }))
        };
        let cadmpeg_ir::design::feature::FeatureOperation::Fillet(value) =
            &mut ir.design.features[4].definition.operation
        else {
            panic!()
        };
        let FilletSet::Edges { edges, section, .. } = &mut value.sets[0] else {
            panic!()
        };
        *edges = Selection::new(
            Anchor::Input,
            Picks::Named(Members::new(vec![pick, outer]).unwrap()),
        );
        section.size = Some(FilletSize::Radius(Dimension::Parameter(radius)));
    }
    ir
}

#[test]
fn face_attached_sketch_in_non_root_component_is_refused() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeError, EncodeInput, Encoder};
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::Storage;

    let mut ir = scenario_c1_ir();
    let mut component = ir.model.product_definitions[0].clone();
    component.id = ProductDefinitionId::mint("synthetic:test:product#component").unwrap();
    component.storage = Storage::Embedded;
    component.bodies.clear();
    ir.design.features[2].component = Some(component.id.clone());
    ir.model.product_definitions.push(component);

    let result = crate::test_support::encoder().plan(
        EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
    );
    let error = result.unwrap_err();
    assert!(matches!(&error, EncodeError::Failed(_)));
    assert!(error
        .to_string()
        .contains("cannot attach a sketch to a face in a non-root component"));
}

#[test]
fn fillet_on_pocket_rim_keeps_lineage_and_parameter() {
    let ir = scenario_c_ir();
    let document = generate(&ir);
    let fillet = &document["features"][4];
    assert_eq!(
        fillet["edge_names"],
        json!(["F2:top|F4:side:circle", "F2:side:l2|F2:top"])
    );
    assert_eq!(fillet["radius"], "fillet_r");
    // The source fillet states no `tangent_chain`, which is a fillet that
    // follows the tangent chain of each edge, and the written fillet states
    // the same.
    assert!(fillet.get("tangent_chain").is_none());
    assert_eq!(fillet["body"], "Body1");
}

pub(super) fn scenario_chamfer_ir() -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::dressup::{Chamfer, ChamferSet, ChamferSize, FilletSet};
    use cadmpeg_ir::design::selection::{Members, Picks, Selection};
    let mut ir = scenario_c_ir();
    let FeatureOperation::Fillet(fillet) = &ir.design.features[4].definition.operation else {
        panic!()
    };
    let FilletSet::Edges { edges, section, .. } = &fillet.sets[0] else {
        panic!()
    };
    let cadmpeg_ir::design::ops::dressup::FilletSize::Radius(radius) =
        section.size.as_ref().unwrap()
    else {
        panic!()
    };
    let Picks::Named(picks) = &edges.picks else {
        panic!()
    };
    let edges = Selection::new(
        edges.at.clone(),
        Picks::Named(Members::new(picks.as_slice().to_vec()).unwrap()),
    );
    let chamfer = Chamfer {
        sets: vec![ChamferSet {
            size: Some(ChamferSize::Distance(radius.clone())),
            ..ChamferSet::new(edges)
        }],
        ..Chamfer::new(fillet.controls.clone())
    };
    ir.design.features[4].name = Some("Chamfer1".into());
    ir.design.features[4].definition.operation = FeatureOperation::Chamfer(Box::new(chamfer));
    ir
}

#[test]
fn chamfer_size_forms_are_written() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::dressup::ChamferSize;
    use cadmpeg_ir::scalar::{InteriorAngle, PositiveLength};
    let mut ir = scenario_chamfer_ir();
    for size in [
        ChamferSize::Distance(Dimension::Literal(PositiveLength::new(1.0).unwrap())),
        ChamferSize::Distances {
            first: Some(Dimension::Literal(PositiveLength::new(1.0).unwrap())),
            second: Some(Dimension::Literal(PositiveLength::new(2.0).unwrap())),
        },
        ChamferSize::DistanceAngle {
            distance: Some(Dimension::Literal(PositiveLength::new(1.0).unwrap())),
            angle: Some(Dimension::Literal(InteriorAngle::new(0.5).unwrap())),
        },
    ] {
        let FeatureOperation::Chamfer(chamfer) = &mut ir.design.features[4].definition.operation
        else {
            panic!()
        };
        chamfer.sets[0].size = Some(size.clone());
        let document = generate(&ir);
        let result = &document["features"][4];
        assert_eq!(result["distance"], "1 mm");
        assert_eq!(result["tangent_chain"], false);
        match size {
            ChamferSize::Distances { .. } => assert_eq!(result["distance2"], "2 mm"),
            ChamferSize::DistanceAngle { .. } => assert_eq!(result["angle"], "0.5 rad"),
            _ => {
                assert!(result.get("angle").is_none());
                assert!(result.get("distance2").is_none());
            }
        }
    }
}

#[test]
fn fillet_sets_write_one_radius_per_edge() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::dressup::{FilletSet, FilletSize};
    use cadmpeg_ir::design::selection::{Members, Picks};
    use cadmpeg_ir::scalar::PositiveLength;
    let mut ir = scenario_c_ir();
    let FeatureOperation::Fillet(fillet) = &mut ir.design.features[4].definition.operation else {
        panic!()
    };
    let FilletSet::Edges { edges, .. } = &fillet.sets[0] else {
        panic!()
    };
    let Picks::Named(picks) = &edges.picks else {
        panic!()
    };
    let picks = picks.as_slice().to_vec();
    let mut first = fillet.sets[0].clone();
    let mut second = first.clone();
    for (set, pick, radius) in [(&mut first, &picks[0], 1.0), (&mut second, &picks[1], 2.0)] {
        let FilletSet::Edges { edges, section, .. } = set else {
            panic!()
        };
        edges.picks = Picks::Named(Members::new(vec![pick.clone()]).unwrap());
        section.size = Some(FilletSize::Radius(Dimension::Literal(
            PositiveLength::new(radius).unwrap(),
        )));
    }
    fillet.sets = vec![first, second];
    let document = generate(&ir);
    let result = &document["features"][4];
    assert_eq!(result["radius"], "1 mm");
    assert_eq!(result["edge_radii"], json!(["1 mm", "2 mm"]));
    assert!(result.get("tangent_chain").is_none());
}

pub(crate) fn dependency_cut_ir() -> CadIr {
    cadmpeg_test_support::solidcraft::dependency_cut_ir(box_document("solidcraft/87"), |source| {
        let decoded = SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(source).unwrap()),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap();
        decoded.ir().clone()
    })
}

#[test]
fn dependency_cut_preserves_live_downstream() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    use std::io::Read;
    let ir = dependency_cut_ir();
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(&ir, None)
                .with_target(TargetRequest::Explicit("solidcraft:container-1-v87")),
        )
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut document_bytes = Vec::new();
    archive
        .by_name(crate::package::DOCUMENT_MEMBER)
        .unwrap()
        .read_to_end(&mut document_bytes)
        .unwrap();
    let document: serde_json::Value =
        cadmpeg_core::serde_erase::json::from_slice(&document_bytes).unwrap();
    let blob = document["features"][0]["step_blob"].as_str().unwrap();
    assert!(archive.by_name(blob).is_ok());
    let features = document["features"].as_array().unwrap();
    assert_eq!(features.len(), 3);
    assert_eq!(
        (features[0]["id"].as_u64(), features[0]["type"].as_str()),
        (Some(1), Some("import"))
    );
    assert_eq!(
        (features[1]["id"].as_u64(), features[1]["type"].as_str()),
        (Some(2), Some("sketch"))
    );
    assert_eq!(
        (
            features[2]["id"].as_u64(),
            features[2]["operation"].as_str()
        ),
        (Some(3), Some("cut"))
    );
    assert_eq!(features[2]["targets"], json!(["Body1"]));
    assert_eq!(document["params"][0]["name"], "r");
}

pub(super) fn revolve_ir() -> CadIr {
    revolve_of(&json!({
        "points":[{"id":"p1","pos":[5.0,0.0]}, {"id":"p2","pos":[10.0,0.0]}, {"id":"p3","pos":[10.0,10.0]}, {"id":"p4","pos":[5.0,10.0]}],
        "curves":[{"id":"l1","type":"line","a":0,"b":1},{"id":"l2","type":"line","a":1,"b":2},{"id":"l3","type":"line","a":2,"b":3},{"id":"l4","type":"line","a":3,"b":0}],
        "constraints":[]}))
}

fn revolve_of(sketch: &serde_json::Value) -> CadIr {
    use cadmpeg_ir::design::construction::{Construction, ConstructionInput, InputReference};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::swept::Revolve;

    use cadmpeg_ir::design::selection::{
        Anchor, Members, PickTarget, Picked, Picks, PrincipalEntity, Selection,
    };
    let source = json!({"format":"solidcraft/87", "name":"Revolve", "units":"mm",
        "params":[{"name":"a","expr":"180 deg","unit":"deg","model":false}],
        "features":[
            {"id":1,"name":"Sketch","type":"sketch","plane":{"type":"origin","name":"XY"},"sketch":sketch},
            {"id":2,"name":"Extrude","type":"extrude","sketch":1,"profiles":{"type":"all"},"extent":{"distance":"5 mm","direction":"positive"},"operation":"new_body"}]});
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
    let parameter = ir.design.parameters[0].id.clone();
    let FeatureOperation::Extrude(extrude) = &ir.design.features[1].definition.operation else {
        panic!()
    };
    let axis = Construction {
        inputs: vec![ConstructionInput {
            reference: Some(InputReference::Picks(Selection::new(
                Anchor::Input,
                Picks::Named(
                    Members::new(vec![Picked::new(PickTarget::Principal {
                        entity: PrincipalEntity::YAxis,
                        container: None,
                    })])
                    .unwrap(),
                ),
            ))),
            ..ConstructionInput::new()
        }],
        after: vec![],
        solution: None,
        mode: None,
        resolved: None,
        resolved_in: std::collections::BTreeMap::new(),
    };
    ir.design.features[1].definition.operation = FeatureOperation::Revolve(Box::new(Revolve {
        axis: Some(axis),
        span: Some(Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(Dimension::Parameter(parameter))),
        }),
        ..Revolve::new(extrude.profile.clone(), extrude.output.clone())
    }));
    ir
}

#[test]
fn generated_revolve_preserves_spans() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::options::SymmetricMeasure;
    let mut ir = revolve_ir();
    let param = ir.design.parameters[0].id.clone();
    let amount = Dimension::Parameter(param);
    let spans = [
        (
            Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(Limit::ThroughAll),
            },
            "-360 deg",
            None,
            false,
        ),
        (
            Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(Limit::Amount(amount.clone())),
            },
            "-(a)",
            None,
            false,
        ),
        (
            Span::Symmetric {
                amount: Some(amount.clone()),
                measure: Some(SymmetricMeasure::Total),
                limit: None,
            },
            "-(a)",
            None,
            true,
        ),
        (
            Span::Between {
                start: Box::new(Limit::Amount(amount.clone())),
                end: Box::new(Limit::Amount(amount)),
            },
            "a",
            Some("a"),
            false,
        ),
    ];
    for (span, expected, second, symmetric) in spans {
        let FeatureOperation::Revolve(revolve) = &mut ir.design.features[1].definition.operation
        else {
            panic!()
        };
        revolve.span = Some(span);
        let document = generate(&ir);
        let feature = &document["features"][1];
        assert_eq!(feature["angle"], expected);
        assert_eq!(feature.get("angle2").and_then(|v| v.as_str()), second);
        assert_eq!(
            feature
                .get("symmetric")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            symmetric
        );
        assert_eq!(feature["axis"], json!({"type":"world","axis":"Y"}));
    }
}

pub(super) fn shell_ir() -> CadIr {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::names::{NameKind, TopoName};
    use cadmpeg_ir::design::options::Thickness;
    use cadmpeg_ir::design::selection::{
        Anchor, Members, PickTarget, Picked, Picks, Selection, Witness,
    };
    let source = json!({"format":"solidcraft/87","name":"Shell","units":"mm",
        "params":[{"name":"t","expr":"2 mm","unit":"mm","model":false}],
        "features":[{"id":1,"name":"Box","type":"box","corner":[0,0,0],"length":"20 mm","width":"20 mm","height":"20 mm","operation":"new_body"},
        {"id":2,"name":"Shell","type":"shell","faces":[[10,10,20]],"thickness":"2 mm","direction":"inside"}]});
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
    let base = ir.design.features[0].id.clone();
    let parameter = ir.design.parameters[0].id.clone();
    let FeatureOperation::Shell(shell) = &mut ir.design.features[1].definition.operation else {
        panic!()
    };
    shell.removed = Selection::new(
        Anchor::Input,
        Picks::Named(
            Members::new(vec![Picked {
                witness: Some(Witness {
                    point: cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                        10.0, 10.0, 20.0,
                    )),
                    direction: Some(cadmpeg_ir::scalar::UnitVector3::Z_AXIS),
                    ..Witness::default()
                }),
                ..Picked::new(PickTarget::Entity(TopoName::Generated {
                    kind: NameKind::Face,
                    feature: base,
                    role: None,
                    generator: None,
                    index: None,
                }))
            }])
            .unwrap(),
        ),
    );
    let Some(Thickness::OneSide { value, .. }) = &mut shell.thickness else {
        panic!()
    };
    *value = Some(Dimension::Parameter(parameter));
    ir
}

#[test]
fn shell_writes_live_thickness_and_face() {
    let ir = shell_ir();
    let doc = generate(&ir);
    assert_eq!(doc["features"][1]["type"], "shell");
    assert_eq!(doc["features"][1]["thickness"], "t");
    assert_eq!(doc["features"][1]["face_names"], json!(["F1:+z"]));
    assert_eq!(doc["features"][1]["faces"], json!([[10.0, 10.0, 20.0]]));
}

#[test]
fn dressup_and_move_records() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let scenarios = [
        (
            json!({"id":2,"name":"Offset","type":"offset_face","faces":[[10,10,20]],"distance":"2 mm"}),
            "offset_face",
        ),
        (
            json!({"id":2,"name":"Draft","type":"draft","faces":[[10,10,20]],"neutral":"XY","pull":[0,0,1],"angle":"0.1 rad"}),
            "draft",
        ),
        (
            json!({"id":2,"name":"Hole","type":"hole","position":[10,10,20],"direction":[0,0,-1],"diameter":"4 mm","depth":"10 mm","hole":{"type":"simple"}}),
            "hole",
        ),
        (
            json!({"id":2,"name":"Hole","type":"hole","position":[10,10,20],"direction":[0,0,-1],"diameter":"4 mm","hole":{"type":"counterbore","cb_diameter":"6 mm","cb_depth":"2 mm"}}),
            "hole",
        ),
    ];
    for (operation, expected) in scenarios {
        let mut ir = shell_ir();
        let FeatureOperation::Shell(shell) = &ir.design.features[1].definition.operation else {
            panic!()
        };
        let selection = shell.removed.clone();
        let source = json!({"format":"solidcraft/87","name":"Features","units":"mm","params":[],"features":[{"id":1,"name":"Box","type":"box","corner":[0,0,0],"length":"20 mm","width":"20 mm","height":"20 mm","operation":"new_body"}, operation]});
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
        let mut op = decoded.ir().design.features[1].definition.operation.clone();
        match &mut op {
            FeatureOperation::Offset(offset) => offset.sets[0].faces = selection,
            FeatureOperation::Draft(draft) => draft.sets[0].faces = Some(selection),
            FeatureOperation::Hole(_) => (),
            _ => panic!("operation was not decoded"),
        }
        ir.design.features[1].definition.operation = op;
        let doc = generate(&ir);
        assert_eq!(doc["features"][1]["type"], expected);
        if expected == "hole" {
            assert_eq!(
                doc["features"][1]["hole"]["type"],
                operation["hole"]["type"]
            );
        }
    }
    let ir = body_operation_ir(
        &json!({"id":2,"name":"Move","type":"move","bodies":["Body1"],"translate":["2 mm","0 mm","0 mm"],"copy":false}),
    );
    let doc = generate(&ir);
    assert_eq!(doc["features"][1]["type"], "move");
    assert_eq!(
        doc["features"][1]["translate"],
        json!(["2 mm", "0 mm", "0 mm"])
    );
    let mut ir = body_operation_ir(
        &json!({"id":2,"name":"Move","type":"move","bodies":["Body1"],"translate":["0 mm","0 mm","0 mm"],"rotate_axis":[0,0,1],"angle":"1 rad","copy":true}),
    );
    let FeatureOperation::TransformBodies(motion) = &mut ir.design.features[1].definition.operation
    else {
        panic!()
    };
    motion.transformation.steps.truncate(1);
    let doc = generate(&ir);
    assert_eq!(doc["features"][1]["rotate_axis"], json!([0.0, 0.0, 1.0]));
    assert_eq!(doc["features"][1]["angle"], "1 rad");
    assert_eq!(doc["features"][1]["copy"], true);
}

pub(super) fn assembly_ir() -> CadIr {
    let mut document = crate::test_support::box_document("solidcraft/87");
    document["params"][0]["expr"] = json!("10 mm");
    document["features"][0]["component"] = json!(1);
    document["components"] = json!([{"id":1,"name":"Block","parent":0}]);
    document["occurrences"] = json!([
        {"id":1,"component":1,"parent":0,"name":"Block:1","transform":[[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,1]],"grounded":true},
        {"id":2,"component":1,"parent":0,"name":"Block:2","transform":[[1,0,0,0],[0,1,0,0],[0,0,1,0],[30,0,0,1]],"grounded":false}
    ]);
    document["body_components"] = json!({"Body1":1});
    document["assembly"] = json!({"joints":[{"id":1,"name":"Rigid","kind":"rigid",
        "a":{"occurrence":1,"snap":{"type":"frame","origin":[30,0,0],"x":[1,0,0],"z":[0,0,1]}},
        "b":{"occurrence":2,"snap":{"type":"frame","origin":[0,0,0],"x":[1,0,0],"z":[0,0,1]}},"flip":true}]});
    let decoded = SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let mut ir = decoded.ir().clone();
    ir.source = None;
    let width = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "w")
        })
        .unwrap()
        .id
        .clone();
    let cadmpeg_ir::design::feature::FeatureOperation::Primitive(primitive) =
        &mut ir.design.features[0].definition.operation
    else {
        panic!("expected box")
    };
    let cadmpeg_ir::design::ops::swept::PrimitiveShape::Box { size } = &mut primitive.shape else {
        panic!("expected box")
    };
    size[0] = Some(cadmpeg_ir::design::dimension::Dimension::Parameter(width));
    ir
}

#[test]
fn assembly_survives_generated_json_round_trip() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::shared::{JointKind, JointMotion};
    let ir = assembly_ir();
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let result = SolidcraftCodec
        .decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let ir = result.ir();
    assert_eq!(ir.model.product_definitions.len(), 2);
    assert_eq!(ir.model.occurrences.len(), 2);
    assert_eq!(
        ir.design
            .scopes
            .iter()
            .flat_map(|scope| scope.occurrences.values())
            .filter(|state| state.grounded == Some(true))
            .count(),
        1
    );
    assert_eq!(ir.design.features.iter().filter(|feature| matches!(&feature.definition.operation, FeatureOperation::Joint(joint) if matches!(joint.kind, JointKind::Motion { motion: JointMotion::Rigid, .. }))).count(), 1);
}

pub(super) fn reversed_plane_ir() -> CadIr {
    use cadmpeg_ir::design::construction::{Construction, PlaneValue};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::swept::{ExtrudeDirection, ExtrudeOrigin};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::Length;
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
    let mut ir = scenario_a_ir();
    let FeatureOperation::Extrude(extrude) = &mut ir.design.features[1].definition.operation else {
        panic!()
    };
    extrude.direction = Some(ExtrudeDirection::ProfileNormal {
        reversed: Some(Dimension::Literal(true)),
    });
    extrude.origin = Some(ExtrudeOrigin::Plane(Construction {
        inputs: vec![],
        after: vec![],
        solution: None,
        mode: None,
        resolved: Some(PlaneValue {
            origin: FinitePoint3::new(Point3::new(0.0, 0.0, 5.0)).unwrap(),
            normal: UnitVector3::Z_AXIS,
            x_axis: UnitVector3::X_AXIS,
        }),
        resolved_in: std::collections::BTreeMap::new(),
    }));
    extrude.span = Some(Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: Box::new(Limit::Amount(Dimension::Literal(
            Length::new(10.0).unwrap(),
        ))),
    });
    ir
}

pub(super) fn partial_revolve_ir() -> CadIr {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::scalar::Angle;
    let mut ir = revolve_ir();
    let FeatureOperation::Revolve(revolve) = &mut ir.design.features[1].definition.operation else {
        panic!()
    };
    revolve.span = Some(Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: Box::new(Limit::Amount(Dimension::Literal(
            Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        ))),
    });
    ir
}

pub(super) fn chord_fillet_ir() -> CadIr {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::dressup::{FilletSet, FilletSize};
    use cadmpeg_ir::design::selection::{Members, Picks};
    let mut ir = scenario_c_ir();
    let FeatureOperation::Fillet(fillet) = &mut ir.design.features[4].definition.operation else {
        panic!()
    };
    let FilletSet::Edges { edges, section, .. } = &mut fillet.sets[0] else {
        panic!()
    };
    let Picks::Named(picks) = &edges.picks else {
        panic!()
    };
    edges.picks = Picks::Named(Members::new(vec![picks.as_slice()[0].clone()]).unwrap());
    let Some(FilletSize::Radius(size)) = &section.size else {
        panic!()
    };
    section.size = Some(FilletSize::Chord(size.clone()));
    ir
}

#[test]
fn generated_dressup_and_reversed_origin_conventions() {
    for (ir, index) in [
        (chord_fillet_ir(), 4),
        (reversed_plane_ir(), 1),
        (partial_revolve_ir(), 1),
    ] {
        let bytes = generated_bytes(&ir);
        let document: serde_json::Value =
            cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
        let feature = &document["features"][index];
        match feature["type"].as_str().unwrap() {
            "fillet" => {
                assert_eq!(feature["style"], json!({"type":"chord"}));
                assert!(feature.get("tangent_chain").is_none());
                let decoded = SolidcraftCodec
                    .decode(
                        &mut Cursor::new(&bytes),
                        &DecodeOptions {
                            demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                            ..DecodeOptions::default()
                        },
                    )
                    .unwrap();
                let cadmpeg_ir::design::feature::FeatureOperation::Fillet(fillet) =
                    &decoded.ir().design.features[index].definition.operation
                else {
                    panic!()
                };
                let cadmpeg_ir::design::ops::dressup::FilletSet::Edges { section, .. } =
                    &fillet.sets[0]
                else {
                    panic!()
                };
                assert!(matches!(
                    section.size,
                    Some(cadmpeg_ir::design::ops::dressup::FilletSize::Chord(_))
                ));
            }
            "extrude" => {
                assert_eq!(feature["extent"]["start_offset"], "5 mm");
                assert_eq!(feature["extent"]["direction"], "negative");
            }
            "revolve" => assert_eq!(
                feature["angle"],
                format!("-({} rad)", std::f64::consts::FRAC_PI_2)
            ),
            _ => panic!(),
        }
    }
}

pub(super) fn isolated_fillet_ir() -> CadIr {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::dressup::FilletSet;
    use cadmpeg_ir::design::selection::{
        Anchor, Members, PickTarget, Picked, Picks, Selection, Witness,
    };
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::FinitePoint3;
    let source = json!({"format":"solidcraft/87", "name":"Fillets", "units":"mm", "params":[], "features":[
        {"id":1,"name":"Box","type":"box","corner":[0,0,0],"length":"20 mm","width":"20 mm","height":"20 mm","operation":"new_body"},
        {"id":2,"name":"Vertical","type":"fillet","edges":[[0,0,10]],"radius":"3 mm"},
        {"id":3,"name":"Top","type":"fillet","edges":[[10,0,20]],"radius":"1 mm"}
    ]});
    let decoded = SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&source).unwrap()),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let mut ir = decoded.ir().clone();
    ir.source = None;
    let target = ir.design.features[0].id.clone();
    for (index, point) in [(1, [0.0, 0.0, 10.0]), (2, [10.0, 0.0, 20.0])] {
        let FeatureOperation::Fillet(fillet) = &mut ir.design.features[index].definition.operation
        else {
            panic!()
        };
        let FilletSet::Edges { edges, .. } = &mut fillet.sets[0] else {
            panic!()
        };
        *edges = Selection::new(
            Anchor::Input,
            Picks::Named(
                Members::new(vec![Picked {
                    witness: Some(Witness {
                        point: Some(FinitePoint3::new(Point3::from(point)).unwrap()),
                        ..Witness::default()
                    }),
                    ..Picked::new(PickTarget::FeatureResult(target.clone()))
                }])
                .unwrap(),
            ),
        );
    }
    ir
}

#[test]
fn a_partial_turn_reads_back_about_its_axis() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::scalar::UnitVector3;
    let written = generate(&partial_revolve_ir());
    let mut constructed = written.clone();
    let sketch = &mut constructed["features"][0]["sketch"];
    let points = sketch["points"].as_array_mut().unwrap();
    let first = points.len();
    points.push(json!({"id":"far1","pos":[-90.0,0.0]}));
    points.push(json!({"id":"far2","pos":[-90.0,5.0]}));
    let curves = sketch["curves"].as_array_mut().unwrap();
    curves.push(json!({"id":"far","type":"line","a":first,"b":first + 1,"construction":true}));
    for document in [written, constructed] {
        let decoded = SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap();
        let FeatureOperation::Revolve(revolve) =
            &decoded.ir().design.features[1].definition.operation
        else {
            panic!("the revolve reads")
        };
        let axis = revolve
            .axis
            .as_ref()
            .and_then(|axis| axis.resolved.as_ref());
        assert_eq!(axis.unwrap().direction, UnitVector3::Y_AXIS);
        let Some(Span::Between { start, end }) = &revolve.span else {
            panic!("the span reads")
        };
        assert_eq!(**start, Limit::AtOrigin);
        let Limit::Amount(Dimension::Literal(angle)) = **end else {
            panic!("the angle reads")
        };
        assert!((angle.get() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    }
}

#[test]
fn a_profile_centred_on_its_axis_turns_along_it() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::scalar::Angle;
    use cadmpeg_ir::scalar::UnitVector3;
    let circle = json!({"points":[{"id":"c","pos":[0.0,10.0]}],
        "curves":[{"id":"circle","type":"circle","c":0,"r":5.0}],"constraints":[]});
    let square = json!({
        "points":[{"id":"p1","pos":[-0.1,0.0]}, {"id":"p2","pos":[0.1,0.0]}, {"id":"p3","pos":[0.1,0.3]}, {"id":"p4","pos":[-0.1,0.3]}],
        "curves":[{"id":"l1","type":"line","a":0,"b":1},{"id":"l2","type":"line","a":1,"b":2},{"id":"l3","type":"line","a":2,"b":3},{"id":"l4","type":"line","a":3,"b":0}],
        "constraints":[]});
    for sketch in [circle, square] {
        let mut ir = revolve_of(&sketch);
        for turn in [std::f64::consts::TAU, 1.0] {
            let FeatureOperation::Revolve(revolve) =
                &mut ir.design.features[1].definition.operation
            else {
                panic!("the revolve is stated")
            };
            revolve.span = Some(Span::one_side(Limit::Amount(Dimension::Literal(
                Angle::new(turn).unwrap(),
            ))));
            let written = generate(&ir);
            assert_eq!(written["features"][1]["angle"], format!("{turn} rad"));
            let decoded = SolidcraftCodec
                .decode(
                    &mut Cursor::new(serde_json::to_vec(&written).unwrap()),
                    &DecodeOptions {
                        demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                        ..DecodeOptions::default()
                    },
                )
                .unwrap();
            let FeatureOperation::Revolve(read) =
                &decoded.ir().design.features[1].definition.operation
            else {
                panic!("the revolve reads")
            };
            let axis = read.axis.as_ref().and_then(|axis| axis.resolved.as_ref());
            assert_eq!(axis.unwrap().direction, UnitVector3::Y_AXIS);
        }
    }
}

#[test]
fn revolve_two_sided_and_flipped_axes_keep_right_hand_sides() {
    use cadmpeg_ir::design::construction::{AxisValue, PostStep};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::Angle;
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
    let mut ir = partial_revolve_ir();
    let angle = |v| Dimension::Literal(Angle::new(v).unwrap());
    let FeatureOperation::Revolve(revolve) = &mut ir.design.features[1].definition.operation else {
        panic!()
    };
    revolve.span = Some(Span::Between {
        start: Box::new(Limit::Amount(angle(0.5))),
        end: Box::new(Limit::Amount(angle(1.0))),
    });
    for case in 0..3 {
        let FeatureOperation::Revolve(revolve) = &mut ir.design.features[1].definition.operation
        else {
            panic!()
        };
        let axis = revolve.axis.as_mut().unwrap();
        if case == 1 {
            axis.inputs[0].reversed = Some(true);
        }
        if case == 2 {
            axis.inputs.clear();
            axis.after = vec![PostStep::Flip(Dimension::Literal(true))];
            axis.resolved = Some(AxisValue {
                origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                direction: UnitVector3::new(cadmpeg_ir::math::Vector3::new(0.0, -1.0, 0.0))
                    .unwrap(),
            });
        }
        let doc = generate(&ir);
        let feature = &doc["features"][1];
        let expected = if case == 0 {
            ("0.5 rad", "1 rad")
        } else {
            ("1 rad", "0.5 rad")
        };
        assert_eq!(feature["angle"], expected.0);
        assert_eq!(feature["angle2"], expected.1);
    }
}

type NativeScenario = (&'static str, fn() -> CadIr);

pub(super) fn native_scenarios() -> [NativeScenario; 14] {
    [
        ("assembly.sc", assembly_ir),
        ("shell.sc", shell_ir),
        ("pattern.sc", rectangular_pattern_ir),
        ("dependency-cut.sc", dependency_cut_ir),
        ("scenario-a.sc", scenario_a_ir),
        ("scenario-b.sc", scenario_b_ir),
        ("revolve.sc", revolve_ir),
        ("partial-revolve.sc", partial_revolve_ir),
        ("reversed-plane.sc", reversed_plane_ir),
        ("chord-fillet.sc", chord_fillet_ir),
        ("isolated-fillet.sc", isolated_fillet_ir),
        ("scenario-c1.sc", scenario_c1_ir),
        ("scenario-c.sc", scenario_c_ir),
        ("scenario-chamfer.sc", scenario_chamfer_ir),
    ]
}
