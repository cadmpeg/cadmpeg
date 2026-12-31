// SPDX-License-Identifier: Apache-2.0
//! Welds, cable routes, configuration rules, motion, saved views, material
//! data, and fabrication features, read and written.

use std::io::Cursor;

use cadmpeg_core::json;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::motion::{ContactMembers, MotionSegment, TracedMotion};
use cadmpeg_ir::design::ops::fabrication::{CellShape, PlateJointKind};
use cadmpeg_ir::design::ops::shared::{Coupling, JointKind};
use cadmpeg_ir::design::parameter::ParameterOwner;
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::design::weld::{WeldKind, WeldRoot};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::physics::material_data::MaterialValue;
use cadmpeg_ir::report::loss::LossNote;
use serde_json::Value;

use crate::loss::SolidcraftLossCode;
use crate::test_support::design_ir;
use crate::SolidcraftCodec;

/// The document that `ir` gives without its source, and the losses.
fn written(name: &str, ir: &CadIr) -> (Value, Vec<LossNote>) {
    let mut copy = ir.clone();
    copy.source = None;
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(&copy, None)
                .with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let losses = plan.report().losses.clone();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    if let Some(cli) = crate::test_support::solidcraft_cli() {
        crate::test_support::run_eval(&cli, name, &bytes);
    }
    let document = cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    (document, losses)
}

/// Whether `selection` names its picks and none is a source name alone.
fn resolved<O: MemberOrder>(selection: &Selection<O>) -> bool {
    matches!(&selection.picks, Picks::Named(picks) if picks
        .as_slice()
        .iter()
        .all(|pick: &Picked| !matches!(pick.target, PickTarget::Native { .. })))
}

fn charged(losses: &[LossNote], code: SolidcraftLossCode) -> usize {
    cadmpeg_test_support::losses::charged_kind(losses, &code.kind()).len()
}

fn losses(document: &Value) -> Vec<LossNote> {
    SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(document).unwrap()),
            &DecodeOptions::default(),
        )
        .unwrap()
        .report()
        .losses
        .clone()
}

fn rectangle(id: u64, name: &str, [x, y]: [f64; 2], [w, h]: [f64; 2]) -> Value {
    json!({
        "id": id, "name": name, "type": "sketch", "plane": {"type": "origin", "name": "XY"},
        "sketch": {
            "points": [
                {"id": "p1", "pos": [x, y]}, {"id": "p2", "pos": [x + w, y]},
                {"id": "p3", "pos": [x + w, y + h]}, {"id": "p4", "pos": [x, y + h]}
            ],
            "curves": [
                {"id": "c1", "type": "line", "a": 0, "b": 1},
                {"id": "c2", "type": "line", "a": 1, "b": 2},
                {"id": "c3", "type": "line", "a": 2, "b": 3},
                {"id": "c4", "type": "line", "a": 3, "b": 0}
            ],
            "constraints": []
        }
    })
}

/// Two plates, each a sketch and an extrusion.
fn plates() -> Value {
    json!({
        "format": "solidcraft/87", "name": "Plates", "units": "mm",
        "params": [
            {"name": "Web", "expr": "2 mm", "unit": "mm", "model": false},
            {"name": "Gap", "expr": "0.1 mm", "unit": "mm", "model": false}
        ],
        "features": [
            rectangle(1, "Sketch1", [0.0, 0.0], [60.0, 40.0]),
            {"id": 2, "name": "Plate1", "type": "extrude", "sketch": 1,
             "profiles": {"type": "all"}, "operation": "new_body",
             "extent": {"distance": "4 mm", "direction": "positive"}},
            rectangle(3, "Sketch2", [60.0, 0.0], [4.0, 40.0]),
            {"id": 4, "name": "Plate2", "type": "extrude", "sketch": 3,
             "profiles": {"type": "all"}, "operation": "new_body",
             "extent": {"distance": "30 mm", "direction": "positive"}}
        ]
    })
}

fn push(document: &mut Value, record: Value) {
    document["features"].as_array_mut().unwrap().push(record);
}

fn weld_settings() -> Value {
    json!({
        "weld_type": "fillet", "symbol_standard": "iso2553_2019_a", "groove": "v",
        "penetration": "full", "root": "as_welded", "tack_mode": "pitch", "add_fillet": false,
        "picks": {"line": [{"edge": [60.0, 20.0, 4.0], "body": "Body1", "index": 5,
                            "name": "F2:side:c2|F2:top"}]},
        "size": {"z": 4.0}, "face": "convex", "size_by_leg": true, "both_sides": false,
        "spans": {"count": 3, "length_mm": 8.0, "pitch_mm": 16.0}, "staggered": true,
        "corners": "", "merge_crossing": true, "field_weld": true, "all_around": false,
        "passes": [1, 2], "side": "arrow", "ends": "square", "process": "135",
        "spot_look": "marks", "reference_plane": "sketch", "density": 7850.0, "quality": "ISO 5817-C",
        "ndt": {"methods": {"VT": 100.0, "UT": 20.0}, "note": "after machining"},
        "treatment": {"preheat": "min 100 °C", "low_hydrogen": true}, "blend_toes": true
    })
}

fn welded() -> Value {
    let mut document = plates();
    let mut butt = weld_settings();
    butt["weld_type"] = json!("butt");
    butt["groove"] = json!("hy");
    butt["penetration"] = json!("partial");
    butt["root"] = json!("backing_permanent");
    butt["root_gap"] = json!(1.5);
    butt["size"] = json!({"s": 3.0});
    butt["size_by_leg"] = json!(false);
    butt["both_sides"] = json!(true);
    butt["other_side"] = json!({
        "weld_type": "fillet", "groove": "v", "penetration": "full", "face": "flat",
        "size_by_leg": false, "size": {"a": 2.5}
    });
    butt["picks"] = json!({"groove": [{"point": [60.0, 0.0, 0.0]}, {"point": [60.0, 40.0, 0.0]}]});
    document["welds"] = json!([
        {"id": 1, "number": 7, "label": "Rib seam", "settings": weld_settings(), "symbol": null},
        {"id": 2, "number": 8, "settings": butt, "symbol": null, "suppressed": true}
    ]);
    document["weld_sequence"] = json!([2, 1]);
    document
}

#[test]
fn a_weld_states_its_seam_symbol_and_procedure() {
    let ir = design_ir(&welded());
    let [fillet, butt] = ir.design.welds.as_slice() else {
        panic!("two welds: {:?}", ir.design.welds)
    };
    assert_eq!([fillet.number, butt.number], [Some(7), Some(8)]);
    assert_eq!([fillet.position, butt.position], [Some(1), Some(0)]);
    let side = fillet.arrow_side.as_ref().unwrap();
    assert_eq!(side.kind, WeldKind::Fillet);
    assert_eq!(side.size.leg.unwrap().get(), 4.0);
    assert!(fillet.other_side.is_none() && fillet.symbol.field_weld);
    let spans = fillet.run.intermittent.as_ref().unwrap();
    assert!(spans.count == 3 && spans.staggered);
    // 7850 kg/m³ is 7.85e-6 kg/mm³.
    assert!((fillet.procedure.density.unwrap().get() - 7.85e-6).abs() < 1.0e-15);
    assert!(resolved(fillet.operands[0].selection.as_ref().unwrap()));

    assert!(butt.suppressed);
    assert_eq!(butt.preparation.root, Some(WeldRoot::PermanentBacking));
    assert!(matches!(
        butt.arrow_side.as_ref().unwrap().kind,
        WeldKind::Groove(_)
    ));
    assert_eq!(butt.other_side.as_ref().unwrap().kind, WeldKind::Fillet);
    assert_eq!(butt.operands[0].points.len(), 2);
}

#[test]
fn a_written_weld_reads_as_the_weld_it_was() {
    let ir = design_ir(&welded());
    let (document, losses) = written("a_written_weld_reads_as_the_weld_it_was", &ir);
    assert_eq!(charged(&losses, SolidcraftLossCode::WriterWeldOmitted), 0);
    let pick = &document["welds"][0]["settings"]["picks"]["line"][0];
    assert_eq!(pick["body"], "Body1");
    assert_eq!(document["weld_sequence"], json!([2, 1]));
    let mut again = design_ir(&document).design.welds;
    // The two units of density are not exact multiples.
    for (again, weld) in again.iter_mut().zip(&ir.design.welds) {
        let (Some(density), Some(stated)) = (&mut again.procedure.density, weld.procedure.density)
        else {
            panic!("a density")
        };
        assert!((density.get() - stated.get()).abs() < 1.0e-18);
        *density = stated;
    }
    assert_eq!(again, ir.design.welds);
}

#[test]
fn a_weld_on_an_edge_without_a_name_is_reported() {
    let mut document = welded();
    document["welds"][0]["settings"]["picks"]["line"][0]["name"] = json!("F9:top|F9:side:c1");
    let ir = design_ir(&document);
    assert!(!resolved(
        ir.design.welds[0].operands[0].selection.as_ref().unwrap()
    ));
    let (document, losses) = written("a_weld_on_an_edge_without_a_name_is_reported", &ir);
    assert_eq!(document["welds"].as_array().unwrap().len(), 1);
    assert_eq!(charged(&losses, SolidcraftLossCode::WriterWeldOmitted), 1);
}

#[test]
fn a_weld_keeps_readable_picks_when_one_pick_is_bad() {
    let mut document = welded();
    document["welds"][0]["settings"]["picks"]["line"]
        .as_array_mut()
        .unwrap()
        .push(json!({"edge": [60.0, 20.0, 4.0], "body": "Body1", "index": 6, "name": 42}));
    let bytes = serde_json::to_vec(&document).unwrap();
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let selection = result.ir().design.welds[0].operands[0]
        .selection
        .as_ref()
        .unwrap();
    let Picks::Named(members) = &selection.picks else {
        panic!("expected named picks, got {:?}", selection.picks);
    };
    let picks = members.as_slice();
    assert_eq!(picks.len(), 2);
    assert!(matches!(picks[0].target, PickTarget::Entity(_)));
    assert!(matches!(picks[1].target, PickTarget::Native { .. }));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("1 unread pick(s)")));
}

#[test]
fn a_weld_setting_that_a_document_refuses_is_reported_and_the_weld_stands() {
    let mut ir = design_ir(&welded());
    let butt = &mut ir.design.welds[1];
    // Only a weld along a drawn path states an angle, and `B7` names no standard.
    butt.preparation.angle = cadmpeg_ir::scalar::Angle::new(1.0);
    butt.procedure.quality = cadmpeg_core::text::NonBlankString::new("B7");
    let (document, losses) = written(
        "a_weld_setting_that_a_document_refuses_is_reported_and_the_weld_stands",
        &ir,
    );
    assert_eq!(charged(&losses, SolidcraftLossCode::WriterWeldOmitted), 1);
    let settings = &document["welds"][1]["settings"];
    assert_eq!(settings["groove"], "hy");
    assert!(settings.get("angle").is_none() && settings.get("quality").is_none());
}

#[test]
fn a_malformed_weld_is_reported_and_the_others_stand() {
    let mut document = welded();
    document["welds"][0]["settings"] = json!(null);
    assert_eq!(design_ir(&document).design.welds.len(), 1);
    assert_eq!(
        charged(&losses(&document), SolidcraftLossCode::WeldUndecoded),
        1
    );
}

fn mechanism() -> Value {
    let frame = |z: f64| {
        json!({"type": "frame", "origin": [0.0, 0.0, z], "x": [1.0, 0.0, 0.0],
               "z": [0.0, 0.0, 1.0]})
    };
    let joint = |id: u64, kind: &str, b: u64, values: Value| {
        let limits = vec![Value::Null; values.as_array().unwrap().len()];
        json!({"id": id, "name": format!("Joint{id}"), "kind": kind, "values": values,
               "limits": limits, "a": {"occurrence": 1, "snap": frame(0.0)},
               "b": {"occurrence": b, "snap": frame(0.0)}, "flip": true, "offset": 0.0,
               "offset_xy": [0.0, 0.0], "angle": 0.0, "suppressed": false})
    };
    let mut document = plates();
    for sketch in [0, 2] {
        let points = [[1.0, 0.0, 10.0], [0.9, 0.4, 10.0], [0.7, 0.7, 10.0]];
        document["features"][sketch]["sketch"]["wires"] =
            json!([{"id": "w1", "pts": points, "space": "world", "fit": points}]);
    }
    let identity = json!([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0]
    ]);
    let parts = 1..=5_u64;
    document["components"] = parts
        .clone()
        .map(|id| json!({"id": id, "name": format!("Part{id}"), "parent": 0}))
        .collect();
    document["occurrences"] = parts
        .map(|id| {
            json!({"id": id, "component": id, "parent": 0, "name": format!("Part{id}:1"),
                         "transform": identity, "grounded": id == 1})
        })
        .collect();
    document["assembly"] = json!({
        "joints": [
            joint(5, "revolute", 2, json!([0.0])), joint(6, "revolute", 3, json!([0.0])),
            joint(7, "slider", 4, json!([0.0])), joint(8, "cylindrical", 5, json!([0.0, 0.0]))
        ],
        "links": [
            {"a": 5, "b": 6, "ratio": -0.5, "offset": 0.25,
             "coupling": {"type": "gear", "ra": "10 mm", "rb": "20 mm"}},
            {"a": 5, "b": 7, "ratio": 12.0,
             "coupling": {"type": "rack_pinion", "radius": "12 mm"}},
            {"a": 8, "ia": 0, "b": 8, "ib": 1, "ratio": 5.0 / std::f64::consts::TAU,
             "coupling": {"type": "screw", "pitch": "5 mm"}},
            {"a": 6, "b": 7, "ratio": 2.0, "offset": 3.0},
            {"a": 6, "b": 7, "ratio": 1.0, "lift": [0.0, 1.0, 0.0, -1.0],
             "coupling": {"type": "cam", "profile": {"type": "sketch", "sketch": 1,
                          "curves": ["c1", "c2", "c3", "c4"]},
                          "follower": {"type": "roller", "radius": "3 mm"}}}
        ],
        "studies": [
            {"id": 1, "name": "Cycle", "steps": 40,
             "keys": [
                 {"joint": 5, "index": 0, "points": [[0.0, 0.0], [20.0, 1.5], [40.0, 3.0]],
                  "easings": ["ease_in_out", "step"]},
                 {"joint": 8, "index": 1, "points": [[0.0, 0.0], [40.0, 8.0]],
                  "exprs": [null, "4 * Web"], "curves": ["t^2"]}
             ],
             "params": [{"step": 10, "name": "Web", "value": "3 mm"}]}
        ],
        "traces": [
            {"sketch": 1, "wire": "w1", "occurrence": [2], "samples": 36, "seeds": [],
             "point": {"occurrence": 2, "snap": frame(10.0)},
             "motion": {"type": "joint", "joint": 5, "index": 0, "from": "0 rad",
                        "to": "1.5 rad"}},
            {"sketch": 3, "wire": "w1", "occurrence": [2], "samples": null, "seeds": [],
             "point": {"occurrence": 2, "snap": frame(10.0)},
             "motion": {"type": "study", "study": 1}}
        ],
        "contact_sets": [
            {"id": 1, "name": "Stops", "occurrences": [2, 3]},
            {"id": 2, "name": "Rest", "occurrences": [3, 4], "suppressed": true}
        ],
        "intended_contacts": [
            {"a": {"occurrence": 2}, "b": {"body": "Body1"}, "reason": "press fit"}
        ],
        "contact_enabled": true
    });
    document
}

fn couplings(ir: &CadIr) -> Vec<&Coupling> {
    ir.design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Joint(joint) => match &joint.kind {
                JointKind::Coupling { coupling, .. } => Some(coupling),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn links_studies_traces_and_contacts_state_the_motion_of_an_assembly() {
    let ir = design_ir(&mechanism());
    let [gear, rack, screw, linear, cam] = couplings(&ir)[..] else {
        panic!("five couplings: {:?}", couplings(&ir))
    };
    assert!(matches!(gear, Coupling::Gear { ratio: Some(_), .. }));
    let Coupling::RackPinion {
        ratio: Some(Dimension::Literal(ratio)),
        ..
    } = rack
    else {
        panic!("a rack: {rack:?}")
    };
    // Radians of the pinion per millimetre of the rack.
    assert!((ratio.get() - 1.0 / 12.0).abs() < 1.0e-15);
    assert!(matches!(screw, Coupling::Screw { pitch: Some(_) }));
    assert!(matches!(linear, Coupling::Linear { offset, .. } if offset.get() == 3.0));
    let Coupling::Cam(cam) = cam else {
        panic!("a cam: {cam:?}")
    };
    assert_eq!(cam.lift.len(), 4);
    assert!(resolved(cam.profile.as_ref().unwrap()));

    let [study] = ir.design.motion_studies.as_slice() else {
        panic!("one study")
    };
    assert_eq!(
        study.joints[0].segments,
        [MotionSegment::EaseInOut, MotionSegment::Hold]
    );
    assert!(matches!(
        study.joints[1].segments[..],
        [MotionSegment::Formula { .. }]
    ));
    assert!(study.joints[1].keys[1].expression.is_some());
    assert_eq!(study.parameters.len(), 1);

    let [by_joint, by_study] = ir.design.motion_traces.as_slice() else {
        panic!("two traces")
    };
    assert!(matches!(&by_joint.motion, TracedMotion::Joint { to, .. } if to.get() == 1.5));
    assert_eq!(by_joint.positions.len(), 3);
    assert!(matches!(&by_study.motion, TracedMotion::Study { study: id } if *id == study.id));

    let [stops, rest, fit] = ir.design.contact_sets.as_slice() else {
        panic!("three contact sets")
    };
    assert!(stops.active && !rest.active && fit.active);
    assert!(matches!(&fit.members, ContactMembers::Selected(members) if resolved(members)));
}

/// §3.3: a coupling owns the parameter of a compound size, as a feature does.
#[test]
fn a_compound_size_of_a_coupling_stays_an_expression() {
    let mut document = mechanism();
    document["assembly"]["links"][2]["coupling"]["pitch"] = json!("Web + 2 mm");
    let ir = design_ir(&document);
    let pitch = |ir: &CadIr| {
        let screw = couplings(ir)[2].clone();
        let Coupling::Screw {
            pitch: Some(Dimension::Parameter(id)),
        } = screw
        else {
            panic!("a bound pitch: {screw:?}")
        };
        let mut parameters = ir.design.parameters.iter();
        parameters.find(|held| held.id == id).unwrap().clone()
    };
    let held = pitch(&ir);
    let Some(ParameterOwner::Feature(owner)) = &held.owner else {
        panic!("a feature owns the pitch: {held:?}")
    };
    let mut features = ir.design.features.iter();
    let owner = features.find(|feature| feature.id == *owner).unwrap();
    let FeatureOperation::Joint(joint) = &owner.definition.operation else {
        panic!("a joint owns the pitch: {owner:?}")
    };
    assert!(matches!(
        &joint.kind,
        JointKind::Coupling {
            coupling: Coupling::Screw { .. },
            ..
        }
    ));
    let (written, _) = written("a_compound_size_of_a_coupling_stays_an_expression", &ir);
    assert_eq!(pitch(&design_ir(&written)).definition, held.definition);
}

#[test]
fn a_written_mechanism_reads_as_the_mechanism_it_was() {
    let ir = design_ir(&mechanism());
    let (document, losses) = written("a_written_mechanism_reads_as_the_mechanism_it_was", &ir);
    assert_eq!(
        charged(&losses, SolidcraftLossCode::WriterMotionOmitted),
        0,
        "{losses:?}"
    );
    let again = design_ir(&document);
    assert_eq!(couplings(&again), couplings(&ir));
    assert_eq!(again.design.motion_studies, ir.design.motion_studies);
    assert_eq!(again.design.motion_traces, ir.design.motion_traces);
    assert_eq!(again.design.contact_sets, ir.design.contact_sets);
}

/// §3.15: the lift is absent where the document does not hold it.
#[test]
fn a_cam_without_a_lift_reads_and_writes_the_same() {
    let with_lift = design_ir(&mechanism());
    let mut document = mechanism();
    let link = document["assembly"]["links"][4].as_object_mut().unwrap();
    link.remove("lift");
    let ir = design_ir(&document);
    assert_eq!(couplings(&ir).len(), couplings(&with_lift).len());
    let Coupling::Cam(cam) = couplings(&ir)[4] else {
        panic!("a cam: {:?}", couplings(&ir))
    };
    assert!(cam.lift.is_empty());
    let (document, losses) = written("a_cam_without_a_lift_reads_and_writes_the_same", &ir);
    assert_eq!(charged(&losses, SolidcraftLossCode::WriterMotionOmitted), 0);
    assert_eq!(couplings(&design_ir(&document)), couplings(&ir));
}

/// SC-07: a study that names a joint without a neutral form does not read.
#[test]
fn a_study_with_a_key_that_does_not_read_is_reported_whole() {
    for (list, key) in [
        (
            "keys",
            json!({"joint": 99, "index": 0, "points": [[0.0, 0.0]]}),
        ),
        ("configs", json!({"step": 500, "config": "Long"})),
        (
            "params",
            json!({"step": 10, "name": "Missing", "value": "3 mm"}),
        ),
    ] {
        let mut document = mechanism();
        document["assembly"]["traces"] = json!([]);
        let study = &mut document["assembly"]["studies"][0];
        if study.get(list).is_none() {
            study[list] = json!([]);
        }
        study[list].as_array_mut().unwrap().push(key);
        assert!(
            design_ir(&document).design.motion_studies.is_empty(),
            "{list}"
        );
        let losses = losses(&document);
        assert_eq!(
            charged(&losses, SolidcraftLossCode::MotionUndecoded),
            1,
            "{list}"
        );
    }
}

#[test]
fn a_study_key_of_a_configuration_is_reported() {
    let mut document = mechanism();
    document["assembly"]["studies"][0]["configs"] = json!([{"step": 5, "config": "Long"}]);
    let ir = design_ir(&document);
    assert_eq!(ir.design.motion_studies[0].configurations.len(), 1);
    let (_, losses) = written("a_study_key_of_a_configuration_is_reported", &ir);
    assert_eq!(charged(&losses, SolidcraftLossCode::WriterMotionOmitted), 1);
}

fn cabled() -> Value {
    let mut document = mechanism();
    document["cable_routes"] = json!([
        {"id": 1, "name": "Feed", "od": 2.5, "lengths": [40.0],
         "anchors": [
             {"occurrence": [1], "component": 1, "point": [0.0, 0.0, 0.0], "radius": 6.0,
              "direction": [0.0, 0.0, 1.0]},
             {"occurrence": [4], "component": 4, "point": [0.0, 30.0, 0.0], "round": true,
              "slides": true, "normal": [0.0, 1.0, 0.0]}
         ],
         "accepted": {"spans": [{"length_mm": 40.0,
                                 "points": [[0.0, 0.0, 0.0], [0.0, 30.0, 0.0]]}],
                      "anchors": [[0.0, 0.0, 0.0], [0.0, 30.0, 0.0]]}},
        {"id": 2, "name": "Ribbon", "section": {"kind": "ribbon", "width": 12.0,
                                                "thickness": 0.8},
         "anchors": [{"occurrence": [1], "component": 1, "point": [1.0, 0.0, 0.0]},
                     {"occurrence": [2], "component": 2, "point": [1.0, 9.0, 0.0]}]}
    ]);
    document
}

#[test]
fn a_cable_route_keeps_its_section_anchors_and_installed_shape() {
    let ir = design_ir(&cabled());
    let [round, ribbon] = ir.design.cable_routes.as_slice() else {
        panic!("two routes")
    };
    assert_eq!(round.span_lengths.len(), 1);
    assert_eq!(round.installed.as_ref().unwrap().spans[0].points.len(), 2);
    assert!(round.anchors[1].sliding && round.anchors[1].rounded);
    assert!(round.anchors[0].native_options.is_empty());
    assert_ne!(round.section, ribbon.section);
    let (document, losses) = written(
        "a_cable_route_keeps_its_section_anchors_and_installed_shape",
        &ir,
    );
    assert_eq!(
        charged(&losses, SolidcraftLossCode::WriterCableRouteOmitted),
        0
    );
    assert_eq!(
        design_ir(&document).design.cable_routes,
        ir.design.cable_routes
    );
}

#[test]
fn route_lengths_of_another_count_stay_a_native_option() {
    let mut document = cabled();
    document["cable_routes"][0]["lengths"] = json!([40.0, 50.0]);
    let ir = design_ir(&document);
    let route = &ir.design.cable_routes[0];
    assert!(route.span_lengths.is_empty());
    let kept = route
        .native_options
        .keys()
        .any(|name| name.as_str().ends_with("lengths"));
    let reported = charged(&losses(&document), SolidcraftLossCode::NativeValueOmitted) > 0;
    assert!(kept || reported, "{:?}", route.native_options);
}

#[test]
fn a_route_with_one_anchor_is_reported() {
    let mut document = cabled();
    document["cable_routes"][1]["anchors"]
        .as_array_mut()
        .unwrap()
        .pop();
    assert_eq!(design_ir(&document).design.cable_routes.len(), 1);
    assert_eq!(
        charged(&losses(&document), SolidcraftLossCode::CableRouteUndecoded),
        1
    );
}

fn ruled() -> Value {
    let mut document = plates();
    document["configs"] = json!({"columns": [], "rows": [], "rules": [
        {"id": "r1", "name": "Thin", "enabled": true, "enforce_on_edit": true,
         "condition": {"type": "all", "conditions": [
             {"type": "parameter", "parameter": "Web", "operator": "lt",
              "expression": "3 mm"},
             {"type": "not", "condition":
                 {"type": "suppression", "feature": 4, "value": true}}]},
         "effect": {"type": "parameter_range", "parameter": "Gap", "minimum": "0 mm",
                    "maximum": "Web / 2"}},
        {"id": "r2", "name": "Sizes", "enabled": false, "condition": {"type": "always"},
         "effect": {"type": "allow_parameter_values", "parameter": "Web",
                    "expressions": ["2 mm", "3 mm"]}},
        {"id": "r3", "name": "No wall", "enabled": true, "condition": {"type": "always"},
         "effect": {"type": "drive_suppression", "feature": 4, "value": true}}
    ]});
    document
}

#[test]
fn configuration_rules_read_and_write_the_same_conditions_and_effects() {
    let ir = design_ir(&ruled());
    let [rules] = ir.design.configuration_rules.as_slice() else {
        panic!("one set of rules")
    };
    assert_eq!(rules.rules.len(), 3);
    assert_eq!(
        [rules.rules[0].active, rules.rules[1].active],
        [true, false]
    );
    let (document, losses) = written(
        "configuration_rules_read_and_write_the_same_conditions_and_effects",
        &ir,
    );
    assert_eq!(
        charged(&losses, SolidcraftLossCode::WriterConfigurationRuleOmitted),
        0
    );
    let again = design_ir(&document).design.configuration_rules;
    assert_eq!(again, ir.design.configuration_rules);
}

#[test]
fn a_configuration_table_that_has_no_record_is_reported() {
    let mut document = ruled();
    document["configs"]["rows"] = json!([{"name": "Long", "values": {}}]);
    document["configs"]["rules"][0]["condition"]["type"] = json!("sometimes");
    let ir = design_ir(&document);
    assert_eq!(ir.design.configuration_rules[0].rules.len(), 2);
    assert_eq!(
        charged(
            &losses(&document),
            SolidcraftLossCode::ConfigurationUndecoded
        ),
        1
    );
}

#[test]
fn views_and_materials_read_and_write_the_same() {
    let mut document = plates();
    document["named_views"] = json!([
        {"name": "Iso", "target": [30.0, 20.0, 0.0], "yaw": 0.5, "pitch": 0.6, "distance": 200.0,
         "fov": 0.7}
    ]);
    document["home_view"] = json!({
        "name": "Home", "target": [0.0, 0.0, 0.0], "yaw": 0.0, "pitch": 0.0, "distance": 100.0,
        "fov": 0.0
    });
    document["saved_sections"] = json!([
        {"name": "Middle", "hatch": true, "planes": [
            {"id": 1, "origin": [30.0, 0.0, 0.0], "normal": [1.0, 0.0, 0.0], "hidden": false}]}
    ]);
    document["user_materials"] = json!([
        {"name": "Plate alloy", "density": 2.7, "physical_card": {
            "schema_version": 1, "designation": "Plate alloy", "family": "metal",
            "sources": [{"id": "s1", "title": "Own test", "kind": "measurement",
                         "license": null, "reference": null}],
            "properties": [
                {"data": {"kind": "elasticity", "model": {"symmetry": "isotropic",
                          "young_modulus_pa": 7.0e10, "poisson_ratio": 0.33}},
                 "conditions": {}, "source_id": "s1"},
                {"data": {"kind": "yield_strength", "pa": 2.4e8}, "conditions": {},
                 "source_id": "s1"}]}}
    ]);
    let ir = design_ir(&document);
    assert_eq!(ir.model.saved_views.len(), 3);
    assert_eq!(
        ir.model
            .saved_views
            .iter()
            .filter(|view| view.section.is_some())
            .count(),
        1
    );
    let data = ir.model.physical_materials[0].data.as_ref().unwrap();
    assert!(
        matches!(
            data.properties[1].value,
            MaterialValue::YieldStrength { .. }
        ),
        "{data:?}"
    );
    let (document, losses) = written("views_and_materials_read_and_write_the_same", &ir);
    for code in [
        SolidcraftLossCode::WriterViewOmitted,
        SolidcraftLossCode::WriterMaterialDataOmitted,
    ] {
        assert_eq!(charged(&losses, code), 0, "{losses:?}");
    }
    let again = design_ir(&document);
    assert_eq!(again.model.saved_views.len(), 3);
    assert_eq!(
        again.model.physical_materials[0].data,
        ir.model.physical_materials[0].data
    );
}

fn fabricated() -> Value {
    let mut document = plates();
    // The second plate stands past both faces of the first, so a slot fits.
    document["features"][3]["extent"]["direction"] = json!("symmetric");
    push(
        &mut document,
        rectangle(5, "Field", [5.0, 5.0], [40.0, 30.0]),
    );
    push(
        &mut document,
        json!({"id": 6, "name": "Vents", "type": "cell_grid", "suppressed": false, "sketch": 5,
               "profiles": {"type": "all"}, "mode": "cut", "shape": "hexagon", "size": "6 mm",
               "dot_grid": "hexagonal", "web": "Web", "angle": "0.5 rad", "clip": "snap",
               "through_all": true, "direction": "positive",
               "targets": ["Body1"]}),
    );
    push(
        &mut document,
        json!({"id": 7, "name": "Bend", "type": "living_hinge", "suppressed": false, "sketch": 5,
               "profiles": {"type": "all"}, "slot_length": "12 mm", "bridge": "2 mm",
               "row_spacing": "Web", "clip": "run_out", "targets": ["Body1"]}),
    );
    push(
        &mut document,
        json!({"id": 8, "name": "Fingers", "type": "finger_joint", "suppressed": true,
               "bodies": ["Body1", "Body2"], "count": 5, "clearance": "Gap", "inverted": true}),
    );
    push(
        &mut document,
        json!({"id": 9, "name": "Tabs", "type": "tab_slot", "suppressed": false,
               "tab_plates": [{"key": 1, "body": "Body1"}],
               "slot_plates": [{"key": 2, "body": "Body2", "near": [60.0, 20.0, 2.0]}],
               "next_plate_key": 3, "count": "2", "tab_width": "8 mm", "clearance": "Gap",
               "relief": "dogbone", "bit_diameter": "1 mm", "relief_tab_roots": true}),
    );
    document
}

#[test]
fn fabrication_features_read_and_write_the_same_operations() {
    let ir = design_ir(&fabricated());
    let operations: Vec<_> = ir.design.features[5..]
        .iter()
        .map(|feature| &feature.definition.operation)
        .collect();
    let [FeatureOperation::CellField(cells), FeatureOperation::LivingHinge(_), FeatureOperation::PlateJoint(fingers), FeatureOperation::PlateJoint(tabs)] =
        operations[..]
    else {
        panic!("four operations: {operations:?}")
    };
    assert!(matches!(cells.cells, CellShape::Hexagon { size: Some(_) }));
    assert!(matches!(
        fingers.kind,
        PlateJointKind::Finger { inverted: true, .. }
    ));
    assert!(matches!(&tabs.kind, PlateJointKind::TabSlot(joint) if joint.relief.is_some()));
    let (document, _) = written(
        "fabrication_features_read_and_write_the_same_operations",
        &ir,
    );
    let again = design_ir(&document);
    for (again, feature) in again.design.features[5..]
        .iter()
        .zip(&ir.design.features[5..])
    {
        assert_eq!(again.definition, feature.definition);
    }
}

#[test]
fn a_document_with_every_record_is_valid() {
    let mut document = fabricated();
    for (key, source) in [
        ("assembly", mechanism()),
        ("components", mechanism()),
        ("occurrences", mechanism()),
        ("cable_routes", cabled()),
        ("configs", ruled()),
        ("welds", welded()),
        ("weld_sequence", welded()),
    ] {
        document[key] = source[key].clone();
    }
    let report = cadmpeg_check::validate::validate_neutral(&design_ir(&document)).unwrap();
    assert!(report.is_ok(), "{:?}", report.findings);
}
