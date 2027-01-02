// SPDX-License-Identifier: Apache-2.0
//! The faces and edges that a dress-up feature picks, by their stored names.

use cadmpeg_core::json;
use serde_json::Value;

use super::{features, loss_codes};
use crate::loss::SolidcraftLossCode;

/// The operations of a design that extrudes a rectangle as feature 2 and then
/// makes `records`, and the loss codes of its decode.
fn dressed(records: &[Value]) -> (Vec<Value>, Vec<String>) {
    let mut timeline = vec![
        json!({"id": 1, "name": "Sketch1", "suppressed": false, "type": "sketch",
            "plane": {"type": "origin", "name": "XY"},
            "sketch": {"points": [
                {"id": "p1", "pos": [0.0, 0.0]}, {"id": "p2", "pos": [20.0, 0.0]},
                {"id": "p3", "pos": [20.0, 10.0]}, {"id": "p4", "pos": [0.0, 10.0]}],
             "curves": [
                {"id": "c1", "type": "line", "a": 0, "b": 1},
                {"id": "c2", "type": "line", "a": 1, "b": 2},
                {"id": "c3", "type": "line", "a": 2, "b": 3},
                {"id": "c4", "type": "line", "a": 3, "b": 0}]}}),
        json!({"id": 2, "name": "Extrude1", "suppressed": false, "type": "extrude", "sketch": 1,
            "profiles": {"type": "all"},
            "extent": {"type": "distance", "distance": "5 mm", "direction": "positive"},
            "operation": "new_body"}),
    ];
    timeline.extend_from_slice(records);
    let document = json!({"format": "solidcraft/87", "name": "Picks", "units": "mm",
        "params": [], "features": timeline});
    let validation =
        cadmpeg_check::validate::validate_neutral(&crate::test_support::design_ir(&document))
            .unwrap();
    assert!(validation.is_ok(), "{:?}", validation.findings);
    let bytes = serde_json::to_vec(&document).unwrap();
    let operations = features(&bytes)
        .into_iter()
        .map(|feature| feature["definition"]["operation"].clone())
        .collect();
    (operations, loss_codes(&bytes))
}

fn unread_selections(codes: &[String]) -> usize {
    let code = SolidcraftLossCode::SelectionUnread.kind().to_string();
    codes.iter().filter(|found| **found == code).count()
}

#[test]
fn a_picked_face_is_the_face_that_its_name_states() {
    let top = json!([[10.0, 5.0, 5.0]]);
    let (operations, codes) = dressed(&[
        json!({"id": 3, "name": "Shell", "type": "shell", "faces": top, "face_names": ["F2:top"],
            "thickness": "1 mm", "direction": "inside"}),
        json!({"id": 4, "name": "Raise", "type": "offset_face", "faces": top,
            "face_names": ["F2:top"], "distance": "1 mm"}),
        json!({"id": 5, "name": "Drop", "type": "delete_face", "faces": top,
            "face_names": ["F2:top"]}),
        json!({"id": 6, "name": "Draft", "type": "draft", "faces": [[10.0, 0.0, 2.0]],
            "face_names": ["F2:side:c1"], "neutral": "XY", "angle": "3 deg"}),
        json!({"id": 7, "name": "Thread", "type": "thread", "face": [10.0, 0.0, 2.0],
            "face_names": ["F2:side:c1"], "designation": "M6"}),
    ]);
    let at = |index: usize, path: &str| operations[index]["value"].pointer(path).unwrap().clone();
    for (index, path, role) in [
        (2, "/removed", "end"),
        (3, "/sets/0/faces", "end"),
        (4, "/faces", "end"),
        (5, "/sets/0/faces", "side"),
        (6, "/face", "side"),
    ] {
        let selection = at(index, path);
        assert_eq!(selection["picks"]["kind"], "named", "{selection}");
        let pick = &selection["picks"]["value"][0];
        assert_eq!(pick["target"]["kind"], "entity");
        let name = &pick["target"]["value"]["value"];
        assert_eq!(name["feature"], "solidcraft:design:feature#2");
        assert_eq!(name["role"]["kind"], role);
    }
    assert_eq!(unread_selections(&codes), 0, "{codes:?}");
}

#[test]
fn a_picked_edge_lies_between_the_two_faces_of_its_name() {
    let edge = json!([[10.0, 0.0, 5.0]]);
    let (operations, codes) = dressed(&[
        json!({"id": 3, "name": "Fillet", "type": "fillet", "edges": edge,
            "edge_names": ["F2:side:c1|F2:top"], "radius": "1 mm"}),
        json!({"id": 4, "name": "Chamfer", "type": "chamfer", "edges": edge,
            "edge_names": ["F2:side:c1|F2:top"], "distance": "1 mm"}),
    ]);
    for operation in &operations[2..] {
        let pick = &operation["value"]["sets"][0]["edges"]["picks"]["value"][0];
        let name = &pick["target"]["value"];
        assert_eq!(name["kind"], "bounded", "{operation}");
        let roles: Vec<_> = name["value"]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|face| face["value"]["role"]["kind"].as_str().unwrap())
            .collect();
        assert_eq!(roles, ["end", "side"]);
        assert_eq!(pick["native"]["value"]["value"], "F2:side:c1|F2:top");
    }
    assert_eq!(unread_selections(&codes), 0, "{codes:?}");
}

#[test]
fn a_pick_without_a_name_that_parses_keeps_its_text_and_is_reported() {
    let (operations, codes) = dressed(&[
        json!({"id": 3, "name": "Fillet", "type": "fillet", "edges": [[10.0, 0.0, 5.0]],
            "edge_names": ["F9:top|F2:top"], "radius": "1 mm"}),
        json!({"id": 4, "name": "Raise", "type": "offset_face", "faces": [[10.0, 5.0, 5.0]],
            "distance": "1 mm"}),
    ]);
    let edges = &operations[2]["value"]["sets"][0]["edges"];
    assert_eq!(edges["picks"]["kind"], "unread");
    assert!(edges["native"][0]
        .as_str()
        .unwrap()
        .contains("F9:top|F2:top"));
    assert_eq!(
        operations[3]["value"]["sets"][0]["faces"]["picks"]["kind"],
        "unread"
    );
    assert_eq!(unread_selections(&codes), 1, "{codes:?}");
}

#[test]
fn a_hole_reads_its_start_face_and_the_tip_below_its_recess() {
    let hole = |id: u32, treatment: Value| {
        json!({"id": id, "name": "Hole", "type": "hole", "position": [10, 5, 5],
            "direction": [0.0, 0.0, -1.0], "diameter": "3 mm", "depth": "4 mm",
            "hole": treatment, "face_names": ["F2:top"], "body": "Body1"})
    };
    let (operations, codes) = dressed(&[
        hole(
            3,
            json!({"type": "counterbore", "cb_diameter": "6 mm", "cb_depth": "1 mm",
            "tip_angle": "118 deg"}),
        ),
        hole(
            4,
            json!({"type": "countersink", "cs_diameter": "6 mm", "cs_angle": "90 deg"}),
        ),
    ]);
    let tip = 118.0_f64.to_radians();
    let first = &operations[2]["value"];
    let angle = first["shape"]["bottom"]["value"]["angle"]["value"]
        .as_f64()
        .unwrap();
    assert!((angle - tip).abs() < 1.0e-12);
    let second = &operations[3]["value"];
    assert_eq!(second["shape"]["head"]["kind"], "countersink");
    assert_eq!(second["shape"]["head"]["value"]["diameter"]["value"], 6.0);
    for hole in [first, second] {
        let start = &hole["start"]["picks"]["value"][0];
        assert_eq!(start["target"]["value"]["value"]["role"]["kind"], "end");
        assert_eq!(
            hole["targets"]["picks"]["value"][0]["target"]["value"],
            "solidcraft:design:feature#2"
        );
    }
    assert_eq!(unread_selections(&codes), 0, "{codes:?}");
}

#[test]
fn a_hole_with_a_field_that_no_neutral_field_states_stays_native() {
    for (field, value) in [
        ("thread", json!({"designation": "M6"})),
        ("points", json!([[4, 5, 5], [16, 5, 5]])),
        ("reference", json!({"sketch": 1})),
    ] {
        let mut hole = json!({"id": 3, "name": "Hole", "type": "hole", "position": [10, 5, 5],
            "direction": [0.0, 0.0, -1.0], "diameter": "3 mm", "hole": {"type": "simple"}});
        hole[field] = value;
        let (operations, codes) = dressed(&[hole]);
        assert_eq!(operations[2]["kind"], "native", "{field}");
        assert!(operations[2]["value"]["native_options"]
            .as_object()
            .unwrap()
            .contains_key(&format!("solidcraft:{field}")));
        assert!(codes.contains(&SolidcraftLossCode::HistoryUndecoded.kind().to_string()));
    }
}

#[test]
fn fillet_edge_radii_are_decoded_per_edge() {
    let (operations, _) = dressed(&[json!({
        "id": 3,
        "name": "Fillet",
        "type": "fillet",
        "edges": [[10.0, 0.0, 5.0], [20.0, 5.0, 5.0]],
        "edge_names": ["F2:side:c1|F2:top", "F2:side:c2|F2:top"],
        "radius": "2 mm",
        "edge_radii": ["2 mm", "5 mm"]
    })]);
    let op = &operations[2];
    assert_eq!(op["kind"], "fillet", "{op}");
    let sets = op["value"]["sets"].as_array().unwrap();
    assert_eq!(sets.len(), 2, "edge_radii collapsed into one set: {op}");
}

#[test]
fn fillet_and_chamfer_with_tangent_chain_true_stay_native() {
    for (kind, extra) in [
        ("fillet", ("radius", json!("2 mm"))),
        ("chamfer", ("distance", json!("2 mm"))),
    ] {
        let mut feature = json!({
            "id": 3,
            "name": kind,
            "type": kind,
            "edges": [[10.0, 0.0, 5.0]],
            "edge_names": ["F2:side:c1|F2:top"],
            "tangent_chain": true
        });
        feature[extra.0] = extra.1;
        let (operations, codes) = dressed(&[feature]);
        assert_eq!(operations[2]["kind"], "native", "{kind}: {operations:?}");
        assert!(operations[2]["value"]["native_options"]
            .as_object()
            .unwrap()
            .contains_key("solidcraft:tangent_chain"));
        assert!(codes.contains(&SolidcraftLossCode::HistoryUndecoded.kind().to_string()));
    }
}

#[test]
fn a_blend_keeps_the_settings_that_no_neutral_operation_states() {
    let stated = json!({
        "id": 3,
        "name": "Fillet",
        "type": "fillet",
        "edges": [[10.0, 0.0, 5.0]],
        "edge_names": ["F2:side:c1|F2:top"],
        "radius": "2 mm",
        "overflow": "keep_edges",
        "turn": "auto",
        "param_names": ["d4"]
    });
    let (operations, _) = dressed(std::slice::from_ref(&stated));
    assert_eq!(operations[2]["kind"], "fillet", "{operations:?}");
    let settings = operations[2]["value"]["source_settings"]
        .as_object()
        .unwrap();
    let names: Vec<_> = settings.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "solidcraft:overflow",
            "solidcraft:param_names",
            "solidcraft:tangent_chain",
            "solidcraft:turn"
        ]
    );
    let mut unchained = stated;
    unchained["tangent_chain"] = json!(false);
    let (operations, _) = dressed(&[unchained]);
    let settings = &operations[2]["value"]["source_settings"];
    assert!(settings.get("solidcraft:tangent_chain").is_none());
}

#[test]
fn a_blend_keeps_the_edges_and_the_body_whose_names_have_no_neutral_form() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    let block = |id: u64, name: &str, corner: [i32; 3]| {
        json!({"id": id, "name": name, "type": "box", "corner": corner,
            "length": "10 mm", "width": "10 mm", "height": "10 mm", "operation": "new_body"})
    };
    let blend = |id: u64, kind: &str, size: &str, body: &str, face: u64, x: f64| {
        let mut record = json!({
            "id": id, "name": format!("{kind}{id}"), "type": kind, "body": body,
            "edges": [[x, 10.0, 5.0]],
            "edge_names": [format!("F{face}:+x|F{face}:+y")],
            "suppressed": false
        });
        record[size] = json!("2 mm");
        record
    };
    let blends = [
        blend(3, "fillet", "radius", "Body2", 2, 40.0),
        blend(4, "chamfer", "distance", "Body1", 1, 10.0),
    ];
    let doc = json!({
        "format": "solidcraft/108", "name": "Blocks", "units": "mm", "params": [],
        "features": [
            block(1, "First", [0, 0, 0]),
            block(2, "Second", [30, 0, 0]),
            blends[0].clone(),
            blends[1].clone()
        ]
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
    let document: Value = cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    let written = document["features"].as_array().unwrap();
    assert_eq!(written.len(), 4, "{written:?}");
    for (written, stated) in written[2..].iter().zip(&blends) {
        for field in ["body", "edges", "edge_names", "type", "id"] {
            assert_eq!(written[field], stated[field], "{field}: {written}");
        }
    }
}

#[test]
fn fillet_keeps_valid_edges_when_one_edge_name_is_unreadable() {
    let (operations, codes) = dressed(&[json!({
        "id": 3,
        "name": "Fillet",
        "type": "fillet",
        "edges": [[10.0, 0.0, 5.0], [20.0, 5.0, 5.0]],
        "edge_names": ["F2:side:c1|F2:top", "bad_edge"],
        "radius": "2 mm",
        "tangent_chain": false
    })]);
    let picks = &operations[2]["value"]["sets"][0]["edges"]["picks"];
    assert_eq!(picks["kind"], "named", "{picks}");
    let members = picks["value"].as_array().unwrap();
    assert_eq!(members.len(), 2, "{members:?}");
    assert_eq!(members[0]["target"]["kind"], "entity");
    assert_eq!(members[1]["target"]["kind"], "native");
    assert_eq!(members[1]["native"]["value"]["value"], "bad_edge");
    assert_eq!(unread_selections(&codes), 1, "{codes:?}");
}

#[test]
fn loft_keeps_unread_slot_for_unreadable_section() {
    let document = json!({
        "format": "solidcraft/87",
        "name": "PartialLoft",
        "units": "mm",
        "params": [],
        "features": [
            {"id": 1, "name": "S1", "suppressed": false, "type": "sketch",
             "plane": {"type": "origin", "name": "XY"},
             "sketch": {"points": [{"id": "p1", "pos": [0.0, 0.0]}],
                        "curves": [{"id": "c1", "type": "circle", "center": 0, "radius": 5.0}]}},
            {"id": 2, "name": "S2", "suppressed": false, "type": "sketch",
             "plane": {"type": "offset", "base": "XY", "offset": 10.0},
             "sketch": {"points": [{"id": "p1", "pos": [0.0, 0.0]}],
                        "curves": [{"id": "c1", "type": "circle", "center": 0, "radius": 3.0}]}},
            {"id": 3, "name": "Loft1", "suppressed": false, "type": "loft",
             "sections": [
                 {"sketch": 1, "profiles": {"type": "all"}},
                 {"sketch": 999, "profiles": {"type": "all"}},
                 {"sketch": 2, "profiles": {"type": "all"}}
             ]}
        ]
    });
    let bytes = serde_json::to_vec(&document).unwrap();
    let op = &features(&bytes)[2]["definition"]["operation"];
    assert_eq!(op["kind"], "loft", "{op}");
    let sections = op["value"]["sections"].as_array().unwrap();
    assert_eq!(sections.len(), 3, "{sections:?}");
    assert_eq!(sections[1]["form"]["picks"]["kind"], "unread");
}

#[test]
fn extrude_fillet_regenerates_after_stripping_source() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    let document = json!({"format": "solidcraft/87", "name": "Regen", "units": "mm",
    "params": [], "features": [
        {"id": 1, "name": "Sketch1", "suppressed": false, "type": "sketch",
         "plane": {"type": "origin", "name": "XY"},
         "sketch": {"points": [
             {"id": "p1", "pos": [0.0, 0.0]}, {"id": "p2", "pos": [20.0, 0.0]},
             {"id": "p3", "pos": [20.0, 10.0]}, {"id": "p4", "pos": [0.0, 10.0]}],
          "curves": [
             {"id": "c1", "type": "line", "a": 0, "b": 1},
             {"id": "c2", "type": "line", "a": 1, "b": 2},
             {"id": "c3", "type": "line", "a": 2, "b": 3},
             {"id": "c4", "type": "line", "a": 3, "b": 0}]}},
        {"id": 2, "name": "Extrude1", "suppressed": false, "type": "extrude", "sketch": 1,
         "profiles": {"type": "all"},
         "extent": {"type": "distance", "distance": "5 mm", "direction": "positive"},
         "operation": "new_body"},
        {"id": 3, "name": "Fillet", "type": "fillet", "edges": [[10.0, 0.0, 5.0]],
         "edge_names": ["F2:side:c1|F2:top"], "radius": "1 mm"}
    ]});
    let ir = crate::test_support::design_ir(&document);
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .expect("extrude + fillet should regenerate without source fidelity");
    let mut out = Vec::new();
    plan.write_to(&mut out).unwrap();
    let written: Value = cadmpeg_core::serde_erase::json::from_slice(&out).unwrap();
    assert_eq!(written["features"][2]["type"], "fillet");
}

#[test]
fn sided_curves_profile_decodes_as_typed_or_reports_loss() {
    let document = json!({"format": "solidcraft/87", "name": "Prof", "units": "mm",
    "params": [], "features": [
        {"id": 1, "name": "Sketch1", "suppressed": false, "type": "sketch",
         "plane": {"type": "origin", "name": "XY"},
         "sketch": {"points": [
             {"id": "p1", "pos": [0.0, 0.0]}, {"id": "p2", "pos": [20.0, 0.0]},
             {"id": "p3", "pos": [20.0, 10.0]}, {"id": "p4", "pos": [0.0, 10.0]}],
          "curves": [
             {"id": "c1", "type": "line", "a": 0, "b": 1},
             {"id": "c2", "type": "line", "a": 1, "b": 2},
             {"id": "c3", "type": "line", "a": 2, "b": 3},
             {"id": "c4", "type": "line", "a": 3, "b": 0}]}},
        {"id": 2, "name": "Extrude1", "suppressed": false, "type": "extrude", "sketch": 1,
         "profiles": {"type": "sided_curves", "loops": [[
             {"curve": "c1", "side": "left"}, {"curve": "c2", "side": "left"},
             {"curve": "c3", "side": "left"}, {"curve": "c4", "side": "left"}]]},
         "extent": {"type": "distance", "distance": "5 mm", "direction": "positive"},
         "operation": "new_body"}
    ]});
    let bytes = serde_json::to_vec(&document).unwrap();
    let ops = features(&bytes);
    let codes = loss_codes(&bytes);
    let kind = ops[1]["definition"]["operation"]["value"]["profile"]["picks"]["value"][0]["target"]
        ["kind"]
        .as_str()
        .unwrap();
    assert_eq!(
        kind, "sketch_region",
        "sided_curves should decode as sketch_region: {ops:?}"
    );
    assert_eq!(unread_selections(&codes), 0, "{codes:?}");
}

#[test]
fn sweep_sided_curves_profile_decodes_as_typed_region() {
    let document = json!({"format": "solidcraft/87", "name": "SweepProf", "units": "mm",
    "params": [], "features": [
        {"id": 1, "name": "ProfileSketch", "suppressed": false, "type": "sketch",
         "plane": {"type": "origin", "name": "XY"},
         "sketch": {"points": [
             {"id": "p1", "pos": [0.0, 0.0]}, {"id": "p2", "pos": [10.0, 0.0]},
             {"id": "p3", "pos": [10.0, 10.0]}, {"id": "p4", "pos": [0.0, 10.0]}],
          "curves": [
             {"id": "c1", "type": "line", "a": 0, "b": 1},
             {"id": "c2", "type": "line", "a": 1, "b": 2},
             {"id": "c3", "type": "line", "a": 2, "b": 3},
             {"id": "c4", "type": "line", "a": 3, "b": 0}]}},
        {"id": 2, "name": "PathSketch", "suppressed": false, "type": "sketch",
         "plane": {"type": "origin", "name": "XZ"},
         "sketch": {"points": [
             {"id": "q1", "pos": [5.0, 0.0]}, {"id": "q2", "pos": [5.0, 20.0]}],
          "curves": [{"id": "l1", "type": "line", "a": 0, "b": 1}]}},
        {"id": 3, "name": "Sweep1", "suppressed": false, "type": "sweep", "sketch": 1,
         "profiles": {"type": "sided_curves", "loops": [[
             {"curve": "c1", "side": "left"}, {"curve": "c2", "side": "left"},
             {"curve": "c3", "side": "left"}, {"curve": "c4", "side": "left"}]]},
         "path_sketch": 2, "path": ["l1"], "operation": "new_body"}
    ]});
    let bytes = serde_json::to_vec(&document).unwrap();
    let ops = features(&bytes);
    let codes = loss_codes(&bytes);
    assert_eq!(
        ops[2]["definition"]["operation"]["kind"], "sweep",
        "{ops:?}"
    );
    let kind = ops[2]["definition"]["operation"]["value"]["section"]["picks"]["value"][0]["target"]
        ["kind"]
        .as_str()
        .unwrap_or_else(|| panic!("missing section target kind: {}", ops[2]));
    assert_eq!(
        kind, "sketch_region",
        "sweep sided_curves should decode as sketch_region: {ops:?}"
    );
    assert_eq!(unread_selections(&codes), 0, "{codes:?}");
}

#[test]
fn fabrication_sided_curves_profiles_decode_as_typed_regions() {
    let profile = json!({"type": "sided_curves", "loops": [[
        {"curve": "c1", "side": "left"}, {"curve": "c2", "side": "left"},
        {"curve": "c3", "side": "left"}, {"curve": "c4", "side": "left"}]]});
    let document = json!({"format": "solidcraft/87", "name": "FabProf", "units": "mm",
    "params": [], "features": [
        {"id": 1, "name": "Box1", "suppressed": false, "type": "box",
         "corner": [0.0, 0.0, 0.0], "length": "20 mm", "width": "20 mm", "height": "4 mm",
         "operation": "new_body"},
        {"id": 2, "name": "Sketch1", "suppressed": false, "type": "sketch",
         "plane": {"type": "origin", "name": "XY"},
         "sketch": {"points": [
             {"id": "p1", "pos": [2.0, 2.0]}, {"id": "p2", "pos": [18.0, 2.0]},
             {"id": "p3", "pos": [18.0, 18.0]}, {"id": "p4", "pos": [2.0, 18.0]}],
          "curves": [
             {"id": "c1", "type": "line", "a": 0, "b": 1},
             {"id": "c2", "type": "line", "a": 1, "b": 2},
             {"id": "c3", "type": "line", "a": 2, "b": 3},
             {"id": "c4", "type": "line", "a": 3, "b": 0}]}},
        {"id": 3, "name": "Vents", "suppressed": false, "type": "cell_grid", "sketch": 2,
         "profiles": profile.clone(), "mode": "cut", "shape": "hexagon", "size": "4 mm",
         "dot_grid": "hexagonal", "web": "1 mm", "clip": "snap", "through_all": true,
         "direction": "positive", "targets": ["Body1"]},
        {"id": 4, "name": "Bend", "suppressed": false, "type": "living_hinge", "sketch": 2,
         "profiles": profile, "slot_length": "8 mm", "bridge": "1 mm",
         "row_spacing": "2 mm", "clip": "run_out", "targets": ["Body1"]},
        {"id": 5, "name": "Missing", "suppressed": false, "type": "living_hinge", "sketch": 2,
         "profiles": {"type": "sided_curves", "loops": [[{"curve": "nope", "side": "left"}]]},
         "slot_length": "8 mm", "bridge": "1 mm", "row_spacing": "2 mm", "clip": "run_out",
         "targets": ["Body1"]}
    ]});
    let bytes = serde_json::to_vec(&document).unwrap();
    let ops = features(&bytes);
    let codes = loss_codes(&bytes);
    for (index, op_kind) in [(2, "cell_field"), (3, "living_hinge")] {
        let op = &ops[index]["definition"]["operation"];
        assert_eq!(op["kind"], op_kind, "{op}");
        let kind = op["value"]["region"]["picks"]["value"][0]["target"]["kind"]
            .as_str()
            .unwrap_or_else(|| panic!("missing region target kind: {op}"));
        assert_eq!(kind, "sketch_region", "{op}");
    }
    assert_eq!(unread_selections(&codes), 1, "{codes:?}");
}

#[test]
fn cylinder_fillet_regenerates_after_stripping_source() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    let document = json!({"format": "solidcraft/87", "name": "CylFillet", "units": "mm",
    "params": [], "features": [
        {"id": 1, "name": "Cyl1", "type": "cylinder", "base": [0.0, 0.0, 0.0],
         "axis": [0.0, 0.0, 1.0], "radius": "5 mm", "height": "10 mm",
         "operation": "new_body"},
        {"id": 2, "name": "Fillet", "type": "fillet", "edges": [[5.0, 0.0, 10.0]],
         "edge_names": ["F1:side|F1:top"], "radius": "1 mm"}
    ]});
    let ir = crate::test_support::design_ir(&document);
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .expect("cylinder + fillet should regenerate without source fidelity");
    let mut out = Vec::new();
    plan.write_to(&mut out).unwrap();
    let written: Value = cadmpeg_core::serde_erase::json::from_slice(&out).unwrap();
    assert_eq!(written["features"][1]["type"], "fillet");
    assert_eq!(written["features"][1]["edge_names"][0], "F1:side|F1:top");
}

#[test]
fn curves_profile_decodes_as_entity_and_unreadable_sweep_counts_unread() {
    let document = json!({"format": "solidcraft/87", "name": "Curves", "units": "mm",
    "params": [], "features": [
        {"id": 1, "name": "Sketch1", "suppressed": false, "type": "sketch",
         "plane": {"type": "origin", "name": "XY"},
         "sketch": {"points": [
             {"id": "p1", "pos": [0.0, 0.0]},
             {"id": "p2", "pos": [4.0, 0.0]}],
          "curves": [
             {"id": "c1", "type": "ellipse", "c": 0, "m": 1, "r": 2.0}]}},
        {"id": 2, "name": "Extrude1", "suppressed": false, "type": "extrude", "sketch": 1,
         "profiles": {"type": "curves", "loops": [["c1"]]},
         "extent": {"type": "distance", "distance": "5 mm", "direction": "positive"},
         "operation": "new_body"},
        {"id": 3, "name": "Path", "suppressed": false, "type": "sketch",
         "plane": {"type": "origin", "name": "XZ"},
         "sketch": {"points": [
             {"id": "p1", "pos": [0.0, 0.0]},
             {"id": "p2", "pos": [0.0, 10.0]}],
          "curves": [{"id": "c1", "type": "line", "a": 0, "b": 1}]}},
        {"id": 4, "name": "Sweep1", "type": "sweep", "sketch": 1,
         "profiles": {"type": "sided_curves", "loops": [[{"curve": "missing", "side": "left"}]]},
         "path_sketch": 3, "path": ["c1"], "operation": "new_body"}
    ]});
    let bytes = serde_json::to_vec(&document).unwrap();
    let ops = features(&bytes);
    let codes = loss_codes(&bytes);
    let ext_kind = ops[1]["definition"]["operation"]["value"]["profile"]["picks"]["value"][0]
        ["target"]["kind"]
        .as_str()
        .unwrap();
    assert_eq!(ext_kind, "sketch_entity", "{ops:?}");
    assert_eq!(unread_selections(&codes), 1, "{codes:?}");
}

#[test]
fn ring_sided_curves_profile_preserves_holes_on_round_trip() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = json!({"format": "solidcraft/87", "name": "Ring", "units": "mm",
    "params": [], "features": [
        {"id": 1, "name": "Sketch1", "suppressed": false, "type": "sketch",
         "plane": {"type": "origin", "name": "XY"},
         "sketch": {"points": [{"id": "c", "pos": [0.0, 0.0]}],
          "curves": [
             {"id": "c_outer", "type": "circle", "c": 0, "r": 10.0},
             {"id": "c_inner", "type": "circle", "c": 0, "r": 4.0}]}},
        {"id": 2, "name": "Extrude1", "suppressed": false, "type": "extrude", "sketch": 1,
         "profiles": {"type": "sided_curves", "loops": [[
             {"curve": "c_outer", "side": "inside"}]]},
         "extent": {"type": "distance", "distance": "5 mm", "direction": "positive"},
         "operation": "new_body"}
    ]});
    let ir = crate::test_support::design_ir(&document);
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .expect("ring profile should write back without source fidelity");
    let mut out = Vec::new();
    plan.write_to(&mut out).unwrap();
    let written: Value = cadmpeg_core::serde_erase::json::from_slice(&out).unwrap();
    assert_eq!(written["features"][1]["profiles"]["type"], "sided_curves");
    let round_tripped = crate::test_support::design_ir(&written);
    let FeatureOperation::Extrude(extrude) = &round_tripped.design.features[1].definition.operation
    else {
        panic!("expected extrude");
    };
    let Picks::Named(picks) = &extrude.profile.picks else {
        panic!("expected named picks");
    };
    let PickTarget::SketchRegion { region, .. } = &picks.as_slice()[0].target else {
        panic!("expected sketch_region: {:?}", picks.as_slice()[0].target);
    };
    let circle_radius = |entity_id: &cadmpeg_ir::design::ids::SketchEntityId| {
        let entity = round_tripped
            .design
            .sketch_entities
            .iter()
            .find(|entity| &entity.id == entity_id)
            .expect("region curve missing from decoded sketch");
        let geometry = match &entity.definition {
            EntityDefinition::Free(curve) => curve,
            EntityDefinition::Defined { solved, .. } => solved.as_ref().expect("solved curve"),
        };
        match geometry {
            PlanarCurve::Circle { radius, .. } => radius.get(),
            other => panic!("expected circle, got {other:?}"),
        }
    };
    assert_eq!(region.outer.len(), 1, "{region:?}");
    assert_eq!(region.holes.len(), 1, "ring hole was dropped: {region:?}");
    assert_eq!(region.holes[0].len(), 1, "{region:?}");
    let outer_r = circle_radius(&region.outer[0].entity);
    let hole_r = circle_radius(&region.holes[0][0].entity);
    assert!((outer_r - 10.0).abs() < 1e-9, "outer radius {outer_r}");
    assert!((hole_r - 4.0).abs() < 1e-9, "hole radius {hole_r}");
    let codes = loss_codes(&out);
    assert_eq!(unread_selections(&codes), 0, "{codes:?}");
}

#[test]
fn curves_profile_multi_curve_loops_decode_as_sketch_region() {
    let make_doc = |profiles: Value| {
        json!({"format": "solidcraft/87", "name": "MultiCurves", "units": "mm",
        "params": [], "features": [
            {"id": 1, "name": "Sketch1", "suppressed": false, "type": "sketch",
             "plane": {"type": "origin", "name": "XY"},
             "sketch": {"points": [
                 {"id": "p1", "pos": [0.0, 0.0]}, {"id": "p2", "pos": [20.0, 0.0]},
                 {"id": "p3", "pos": [20.0, 10.0]}, {"id": "p4", "pos": [0.0, 10.0]}],
              "curves": [
                 {"id": "l1", "type": "line", "a": 0, "b": 1},
                 {"id": "l2", "type": "line", "a": 1, "b": 2},
                 {"id": "l3", "type": "line", "a": 2, "b": 3},
                 {"id": "l4", "type": "line", "a": 3, "b": 0}]}},
            {"id": 2, "name": "Extrude1", "suppressed": false, "type": "extrude", "sketch": 1,
             "profiles": profiles,
             "extent": {"type": "distance", "distance": "5 mm", "direction": "positive"},
             "operation": "new_body"}
        ]})
    };
    for profiles in [
        json!({"type": "curves", "loops": [["l1", "l2", "l3", "l4"]]}),
        json!({
            "type": "curves",
            "loops": [["l1", "l2", "l3", "l4"]],
            "sides": [[
                {"curve": "l1", "side": "left"}, {"curve": "l2", "side": "left"},
                {"curve": "l3", "side": "left"}, {"curve": "l4", "side": "left"}
            ]]
        }),
    ] {
        let doc = make_doc(profiles);
        let validation =
            cadmpeg_check::validate::validate_neutral(&crate::test_support::design_ir(&doc))
                .unwrap();
        assert!(validation.is_ok(), "{:?}", validation.findings);
        let bytes = serde_json::to_vec(&doc).unwrap();
        let ops = features(&bytes);
        let codes = loss_codes(&bytes);
        let kind = ops[1]["definition"]["operation"]["value"]["profile"]["picks"]["value"][0]
            ["target"]["kind"]
            .as_str()
            .unwrap();
        assert_eq!(kind, "sketch_region", "{ops:?}");
        assert_eq!(unread_selections(&codes), 0, "{codes:?}");
    }
    // Mismatched sides or unknown curves fail closed to native + selection-unread.
    for bad in [
        json!({
            "type": "curves",
            "loops": [["l1", "l2", "l3", "l4"]],
            "sides": [[{"curve": "l1", "side": "right"}]]
        }),
        json!({"type": "curves", "loops": [["l1", "missing"]]}),
    ] {
        let bytes = serde_json::to_vec(&make_doc(bad)).unwrap();
        let ops = features(&bytes);
        let codes = loss_codes(&bytes);
        let kind = ops[1]["definition"]["operation"]["value"]["profile"]["picks"]["value"][0]
            ["target"]["kind"]
            .as_str()
            .unwrap();
        assert_eq!(kind, "native", "{ops:?}");
        assert_eq!(unread_selections(&codes), 1, "{codes:?}");
    }
}

#[test]
fn pattern_explicit_body_name_resolves_in_combine() {
    let document = json!({"format": "solidcraft/87", "name": "PatCombine", "units": "mm",
    "params": [], "features": [
        {"id": 1, "name": "Box1", "type": "box", "corner": [0.0, 0.0, 0.0],
         "length": "10 mm", "width": "10 mm", "height": "5 mm",
         "operation": "new_body", "body_names": ["Base"]},
        {"id": 2, "name": "Foot", "type": "box", "corner": [0.0, 0.0, -2.0],
         "length": "3 mm", "width": "3 mm", "height": "2 mm",
         "operation": "new_body", "body_names": ["Foot"]},
        {"id": 3, "name": "Pat", "type": "pattern", "bodies": ["Foot"],
         "body_names": ["Foot (2)"], "features": [],
         "pattern": {"type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": "2", "spacing1": "7 mm"}},
        {"id": 4, "name": "Combine1", "type": "combine", "target": "Base",
         "tools": ["Foot", "Foot (2)"], "operation": "join", "keep_tools": false}
    ]});
    let validation =
        cadmpeg_check::validate::validate_neutral(&crate::test_support::design_ir(&document))
            .unwrap();
    assert!(validation.is_ok(), "{:?}", validation.findings);
    let bytes = serde_json::to_vec(&document).unwrap();
    let codes = loss_codes(&bytes);
    assert_eq!(unread_selections(&codes), 0, "{codes:?}");
    let ops = features(&bytes);
    let tools = ops[3]["definition"]["operation"]["value"]["tools"]["picks"]["value"]
        .as_array()
        .unwrap();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0]["target"]["value"], "solidcraft:design:feature#2");
    assert_eq!(tools[1]["target"]["value"], "solidcraft:design:feature#3");
}

#[test]
fn body_indexed_face_and_edge_names_resolve_through_sole_maker() {
    let document = json!({"format": "solidcraft/87", "name": "BodyFaces", "units": "mm",
    "params": [], "features": [
        {"id": 1, "name": "Panel", "type": "box", "corner": [0.0, 0.0, 0.0],
         "length": "20 mm", "width": "10 mm", "height": "5 mm",
         "operation": "new_body", "body_names": ["Panel"]},
        {"id": 2, "name": "Chamfer1", "type": "chamfer",
         "edges": [[0.0, 5.0, 5.0]],
         "edge_names": ["Panel:face:2|Panel:face:4"],
         "distance": "1 mm", "body": "Panel"},
        {"id": 3, "name": "Shell1", "type": "shell",
         "faces": [[10.0, 5.0, 5.0]],
         "face_names": ["Panel:face:5"],
         "thickness": "1 mm", "direction": "inside", "body": "Panel"}
    ]});
    let validation =
        cadmpeg_check::validate::validate_neutral(&crate::test_support::design_ir(&document))
            .unwrap();
    assert!(validation.is_ok(), "{:?}", validation.findings);
    let bytes = serde_json::to_vec(&document).unwrap();
    let codes = loss_codes(&bytes);
    assert_eq!(unread_selections(&codes), 0, "{codes:?}");
    let ops = features(&bytes);
    let edge_pick =
        &ops[1]["definition"]["operation"]["value"]["sets"][0]["edges"]["picks"]["value"][0];
    assert_eq!(edge_pick["target"]["value"]["kind"], "bounded");
    let faces = edge_pick["target"]["value"]["value"]["faces"]
        .as_array()
        .unwrap();
    assert_eq!(faces.len(), 2);
    for (face, idx) in faces.iter().zip([2, 4]) {
        assert_eq!(face["value"]["kind"], "face");
        assert_eq!(face["value"]["feature"], "solidcraft:design:feature#1");
        assert!(face["value"].get("role").is_none());
        assert_eq!(face["value"]["index"], idx);
    }
    let face_pick = &ops[2]["definition"]["operation"]["value"]["removed"]["picks"]["value"][0];
    assert_eq!(face_pick["target"]["value"]["kind"], "generated");
    assert_eq!(
        face_pick["target"]["value"]["value"]["feature"],
        "solidcraft:design:feature#1"
    );
    assert!(face_pick["target"]["value"]["value"].get("role").is_none());
    assert_eq!(face_pick["target"]["value"]["value"]["index"], 5);

    // Unknown or split body names fail closed to unread.
    let bad = json!({"format": "solidcraft/87", "name": "BadBodyFaces", "units": "mm",
    "params": [], "features": [
        {"id": 1, "name": "Panel", "type": "box", "corner": [0.0, 0.0, 0.0],
         "length": "20 mm", "width": "10 mm", "height": "5 mm",
         "operation": "new_body", "body_names": ["Panel"]},
        {"id": 2, "name": "Split1", "type": "split_body", "body": "Panel",
         "plane": {"type": "origin", "name": "XY"}},
        {"id": 3, "name": "Shell1", "type": "shell",
         "faces": [[10.0, 5.0, 5.0]],
         "face_names": ["Panel:face:5"],
         "thickness": "1 mm", "direction": "inside", "body": "Panel"},
        {"id": 4, "name": "Chamfer1", "type": "chamfer",
         "edges": [[0.0, 5.0, 5.0]],
         "edge_names": ["Missing:face:0|Missing:face:1"],
         "distance": "1 mm"}
    ]});
    let bytes = serde_json::to_vec(&bad).unwrap();
    let codes = loss_codes(&bytes);
    assert_eq!(unread_selections(&codes), 1, "{codes:?}");
    let ops = features(&bytes);
    assert_eq!(
        ops[2]["definition"]["operation"]["value"]["removed"]["picks"]["kind"],
        "unread"
    );
    assert_eq!(
        ops[3]["definition"]["operation"]["value"]["sets"][0]["edges"]["picks"]["kind"],
        "unread"
    );
}

#[test]
fn curves_profile_ignores_unselected_duplicate_reversed_line() {
    let document = json!({"format": "solidcraft/87", "name": "DupLine", "units": "mm",
    "params": [], "features": [
        {"id": 1, "name": "Sketch1", "suppressed": false, "type": "sketch",
         "plane": {"type": "origin", "name": "XY"},
         "sketch": {"points": [
             {"id": "p1", "pos": [0.0, 10.0]},
             {"id": "p2", "pos": [0.0, 0.0]},
             {"id": "c1", "pos": [0.0, 5.0]}],
          "curves": [
             {"id": "l1", "type": "line", "a": 0, "b": 1},
             {"id": "a1", "type": "arc", "a": 0, "b": 1, "c": 2},
             {"id": "l5", "type": "line", "a": 1, "b": 0}]}},
        {"id": 2, "name": "Extrude1", "suppressed": false, "type": "extrude", "sketch": 1,
         "profiles": {
             "type": "curves",
             "loops": [["l1", "a1"]],
             "sides": [[{"curve": "a1", "side": "inside"}, {"curve": "l1", "side": "right"}]]
         },
         "extent": {"type": "distance", "distance": "5 mm", "direction": "positive"},
         "operation": "new_body"}
    ]});
    let validation =
        cadmpeg_check::validate::validate_neutral(&crate::test_support::design_ir(&document))
            .unwrap();
    assert!(validation.is_ok(), "{:?}", validation.findings);
    let bytes = serde_json::to_vec(&document).unwrap();
    let codes = loss_codes(&bytes);
    assert_eq!(unread_selections(&codes), 0, "{codes:?}");
    let ops = features(&bytes);
    let target =
        &ops[1]["definition"]["operation"]["value"]["profile"]["picks"]["value"][0]["target"];
    assert_eq!(target["kind"], "sketch_region", "{target}");
    let outer = target["value"]["region"]["outer"].as_array().unwrap();
    assert_eq!(outer.len(), 2, "{outer:?}");
}

#[test]
fn cached_body_face_names_populate_design_and_evaluation_names() {
    use std::io::Cursor;

    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_ir::design::names::{NameKind, TopoName};
    use cadmpeg_ir::design::refs::EntityRef;

    use crate::SolidcraftCodec;

    let fixture = include_bytes!("../../tests/fixtures/cli-saved.sc");
    let members = crate::test_support::members(fixture);
    let get = |name: &str| {
        members
            .iter()
            .find(|(member, _)| member == name)
            .map(|(_, bytes)| bytes.clone())
            .unwrap()
    };
    let build = |face_names: Value, two_states: bool| {
        let mut doc: Value =
            cadmpeg_core::serde_erase::json::from_slice(&get("document.json")).unwrap();
        doc["features"].as_array_mut().unwrap().push(json!({
            "id": 2,
            "name": "Chamfer1",
            "suppressed": false,
            "type": "chamfer",
            "body": "Body1",
            "edges": [[10.0, 10.0, 5.0]],
            "edge_names": ["Body1:face:0|Body1:face:1"],
            "distance": "1 mm"
        }));
        let doc_bytes = serde_json::to_vec(&doc).unwrap();
        let payload = get("cache/bodies.bin");
        let mut manifest: Value =
            cadmpeg_core::serde_erase::json::from_slice(&get("cache/model.json")).unwrap();
        manifest["document"] = Value::String(cadmpeg_ir::hash::sha256_hex(&doc_bytes));
        manifest["model"]["names"] = json!([{"faces": face_names}]);
        if two_states {
            let state0 = manifest["model"]["states"][0].clone();
            manifest["model"]["states"] = json!([state0.clone(), state0]);
            manifest["model"]["features"] = json!([
                {"id": 1, "skipped": false, "state": 0},
                {"id": 2, "skipped": false, "state": 1}
            ]);
        }
        let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
        crate::test_support::container(
            &doc,
            &[
                ("cache/model.json", &manifest_bytes),
                ("cache/bodies.bin", &payload),
            ],
        )
    };
    let valid_names = json!([
        "Body1:face:0",
        "Body1:face:1",
        "Body1:face:2",
        "Body1:face:3",
        "Body1:face:4",
        "Body1:face:5"
    ]);
    let options = DecodeOptions {
        demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };

    // Single-state cache: design.names holds all 6 faces and check has zero warnings.
    let single = SolidcraftCodec
        .decode(
            &mut Cursor::new(build(valid_names.clone(), false)),
            &options,
        )
        .unwrap();
    let single_faces: Vec<_> = single
        .ir()
        .design
        .names
        .entries()
        .iter()
        .filter(|(entity, _)| matches!(entity, EntityRef::Face(_)))
        .collect();
    assert_eq!(single_faces.len(), 6);
    for (_, entry) in &single_faces {
        let Some(TopoName::Generated {
            kind,
            feature,
            role,
            index,
            ..
        }) = &entry.name
        else {
            panic!("expected generated face name, got {:?}", entry.name);
        };
        assert_eq!(*kind, NameKind::Face);
        assert_eq!(feature.as_str(), "solidcraft:design:feature#1");
        assert!(role.is_none());
        assert!(index.is_some());
    }
    let single_check = cadmpeg_check::validate::validate_neutral(single.ir()).unwrap();
    assert!(single_check.is_ok(), "{:?}", single_check.findings);
    assert!(
        single_check
            .findings
            .iter()
            .all(|f| f.rule.as_str() != "design.entity-pick-name-matches-no-entity"),
        "{:?}",
        single_check.findings
    );

    // Two-state cache: evaluation state resolves the chamfer edge pick cleanly too.
    let two = SolidcraftCodec
        .decode(&mut Cursor::new(build(valid_names, true)), &options)
        .unwrap();
    assert_eq!(two.ir().design.evaluations.len(), 1);
    let two_check = cadmpeg_check::validate::validate_neutral(two.ir()).unwrap();
    assert!(two_check.is_ok(), "{:?}", two_check.findings);
    assert!(
        two_check
            .findings
            .iter()
            .all(|f| f.rule.as_str() != "design.entity-pick-name-matches-no-entity"),
        "{:?}",
        two_check.findings
    );

    // Mismatched face-name length: no EntityRef::Face entries are emitted.
    let bad = SolidcraftCodec
        .decode(
            &mut Cursor::new(build(json!(["Body1:face:0"]), false)),
            &options,
        )
        .unwrap();
    let bad_faces = bad
        .ir()
        .design
        .names
        .entries()
        .keys()
        .filter(|entity| matches!(entity, EntityRef::Face(_)))
        .count();
    assert_eq!(bad_faces, 0);
}
